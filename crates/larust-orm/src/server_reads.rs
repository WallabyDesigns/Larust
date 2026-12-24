use futures_util::TryStreamExt;
use sqlx::any::{AnyRow, AnyTypeInfoKind};
use sqlx::pool::PoolConnection;
use sqlx::{ColumnIndex, Database, Decode, FromRow, Pool, Row, ValueRef};
use sqlx_core::any::AnyValueKind;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, SemaphorePermit};

const LEASE_LIFETIME: Duration = Duration::from_secs(5);

pub(crate) struct ModelDecoder<T, R> {
    pub(crate) columns: &'static [&'static str],
    pub(crate) decode: fn(&R, &[usize]) -> sqlx::Result<T>,
}

pub(crate) async fn collect_models<T, R>(
    mut rows: impl futures_util::TryStream<Ok = R, Error = sqlx::Error> + Unpin,
    decoder: ModelDecoder<T, R>,
) -> sqlx::Result<Vec<T>>
where
    R: Row,
    for<'name> &'name str: ColumnIndex<R>,
{
    let Some(first) = rows.try_next().await? else {
        return Ok(Vec::new());
    };
    let ordinals = decoder
        .columns
        .iter()
        .map(|name| name.index(&first))
        .collect::<sqlx::Result<Vec<_>>>()?;
    let mut models = vec![(decoder.decode)(&first, &ordinals)?];
    drop(first);
    while let Some(row) = rows.try_next().await? {
        models.push((decoder.decode)(&row, &ordinals)?);
    }
    Ok(models)
}

/// Reuse a lease only after the server's complete SELECT response has
/// been consumed. Interrupted or failed queries drop the lease through SQLx.
pub(crate) struct ReadPool<DB: Database> {
    pool: Pool<DB>,
    permits: Semaphore,
    idle: Arc<Mutex<Vec<IdleConnection<DB>>>>,
}

struct IdleConnection<DB: Database> {
    connection: PoolConnection<DB>,
    acquired: Instant,
}

impl<DB: Database> ReadPool<DB>
where
    for<'c> &'c mut DB::Connection: sqlx::Executor<'c, Database = DB>,
{
    pub(crate) fn new(pool: Pool<DB>) -> Self {
        let max_connections = pool.options().get_max_connections();
        let idle = Arc::new(Mutex::new(Vec::<IdleConnection<DB>>::new()));
        let leases = Arc::downgrade(&idle);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LEASE_LIFETIME).await;
                let Some(leases) = leases.upgrade() else {
                    return;
                };
                leases
                    .lock()
                    .unwrap()
                    .retain(|entry| entry.acquired.elapsed() < LEASE_LIFETIME);
            }
        });
        Self {
            pool,
            permits: Semaphore::new(max_connections as usize),
            idle,
        }
    }

    pub(crate) async fn acquire(&self) -> sqlx::Result<ReadLease<'_, DB>> {
        if let Ok(permit) = self.permits.try_acquire() {
            return self.acquire_with_permit(permit).await;
        }
        tokio::time::timeout(
            self.pool.options().get_acquire_timeout(),
            self.acquire_lease(),
        )
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)?
    }

    async fn acquire_lease(&self) -> sqlx::Result<ReadLease<'_, DB>> {
        let permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| sqlx::Error::PoolClosed)?;
        self.acquire_with_permit(permit).await
    }

    async fn acquire_with_permit<'a>(
        &'a self,
        permit: SemaphorePermit<'a>,
    ) -> sqlx::Result<ReadLease<'a, DB>> {
        let idle = self.idle.lock().unwrap().pop();
        let (connection, acquired) = match idle {
            Some(entry) if entry.acquired.elapsed() < LEASE_LIFETIME => {
                (entry.connection, entry.acquired)
            }
            expired => {
                drop(expired);
                (self.pool.acquire().await?, Instant::now())
            }
        };
        Ok(ReadLease {
            pool: self,
            connection,
            acquired,
            _permit: permit,
        })
    }
}

pub(crate) struct ReadLease<'a, DB: Database> {
    pool: &'a ReadPool<DB>,
    pub(crate) connection: PoolConnection<DB>,
    acquired: Instant,
    _permit: SemaphorePermit<'a>,
}

impl<DB: Database> ReadLease<'_, DB> {
    pub(crate) fn reuse(self) {
        // Return busy leases to SQLx periodically so it can enforce its
        // connection lifetime policy as well as check idle connections.
        if self.acquired.elapsed() < LEASE_LIFETIME {
            self.pool.idle.lock().unwrap().push(IdleConnection {
                connection: self.connection,
                acquired: self.acquired,
            });
        }
    }
}

/// Decode a single SELECT using the same column metadata and value kinds as
/// SQLx Any, reusing their storage across rows. The connection stays under
/// SQLx's control if streaming or model decoding is interrupted.
pub(crate) async fn collect<T, R>(
    mut rows: impl futures_util::TryStream<Ok = R, Error = sqlx::Error> + Unpin,
) -> sqlx::Result<Vec<T>>
where
    T: for<'r> FromRow<'r, AnyRow>,
    R: Row,
    usize: ColumnIndex<R>,
    AnyRow: for<'r> TryFrom<&'r R, Error = sqlx::Error>,
    for<'r> &'r str: Decode<'r, R::Database>,
    for<'r> &'r [u8]: Decode<'r, R::Database>,
    bool: for<'r> Decode<'r, R::Database>,
    i16: for<'r> Decode<'r, R::Database>,
    i32: for<'r> Decode<'r, R::Database>,
    i64: for<'r> Decode<'r, R::Database>,
    f32: for<'r> Decode<'r, R::Database>,
    f64: for<'r> Decode<'r, R::Database>,
{
    let Some(first) = rows.try_next().await? else {
        return Ok(Vec::new());
    };
    let mut row = AnyRow::try_from(&first)?;
    let mut models = vec![T::from_row(&row)?];
    drop(first);
    while let Some(next) = rows.try_next().await? {
        // MySQL and PostgreSQL describe the types once per result set.
        for (column, value) in row.columns.iter().zip(&mut row.values) {
            let raw = next.try_get_raw(column.ordinal)?;
            let kind = column.type_info.kind;
            if raw.is_null() {
                value.kind = AnyValueKind::Null(kind);
                continue;
            }
            value.kind = match kind {
                AnyTypeInfoKind::Null => AnyValueKind::Null(kind),
                AnyTypeInfoKind::Bool => AnyValueKind::Bool(decode(raw)?),
                AnyTypeInfoKind::SmallInt => AnyValueKind::SmallInt(decode(raw)?),
                AnyTypeInfoKind::Integer => AnyValueKind::Integer(decode(raw)?),
                AnyTypeInfoKind::BigInt => AnyValueKind::BigInt(decode(raw)?),
                AnyTypeInfoKind::Real => AnyValueKind::Real(decode(raw)?),
                AnyTypeInfoKind::Double => AnyValueKind::Double(decode(raw)?),
                AnyTypeInfoKind::Text => {
                    let text: &str = decode(raw)?;
                    if let AnyValueKind::Text(existing) = &mut value.kind {
                        if let Some(buffer) = Arc::get_mut(existing) {
                            buffer.clear();
                            buffer.push_str(text);
                            continue;
                        }
                    }
                    AnyValueKind::Text(Arc::new(text.to_owned()))
                }
                AnyTypeInfoKind::Blob => {
                    let data: &[u8] = decode(raw)?;
                    if let AnyValueKind::Blob(existing) = &mut value.kind {
                        if let Some(buffer) = Arc::get_mut(existing) {
                            buffer.clear();
                            buffer.extend_from_slice(data);
                            continue;
                        }
                    }
                    AnyValueKind::Blob(Arc::new(data.to_vec()))
                }
            };
        }
        models.push(T::from_row(&row)?);
    }
    Ok(models)
}

fn decode<'r, DB: Database, T: Decode<'r, DB>>(raw: DB::ValueRef<'r>) -> sqlx::Result<T> {
    T::decode(raw).map_err(sqlx::Error::Decode)
}
