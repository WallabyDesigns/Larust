//! Coalesce queued model inserts on one connection from the writer pool.

use crate::Backend;
use larust_core::AppError;
use sqlx::{AnyConnection, AnyPool, Connection, Executor};
use std::{
    any::Any,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{timeout_at, Duration, Instant};

const MAX_GROUP: usize = 32;
const QUEUE_CAPACITY: usize = 256;
const MYSQL_BATCH_TARGET: usize = 5;
const MYSQL_BATCH_WAIT: Duration = Duration::from_millis(1);
const SAVEPOINT: &str = "SAVEPOINT larust_model_insert";
const ROLLBACK: &str = "ROLLBACK TO SAVEPOINT larust_model_insert";
const RELEASE: &str = "RELEASE SAVEPOINT larust_model_insert";

type Value = Box<dyn Any + Send>;
type InsertResult = Result<Value, AppError>;
type Insert<'c> = Pin<Box<dyn Future<Output = InsertResult> + Send + 'c>>;
type Operation = Box<dyn for<'c> FnOnce(&'c mut AnyConnection) -> Insert<'c> + Send>;

struct PendingInsert {
    operation: Operation,
    reply: oneshot::Sender<InsertResult>,
    admission: Option<Admission>,
}

pub(crate) struct GroupWriter {
    sender: mpsc::Sender<PendingInsert>,
    admission: Option<Arc<Mutex<AdmissionState>>>,
    direct_limit: usize,
}

#[derive(Default)]
struct AdmissionState {
    direct: usize,
    grouped: usize,
}

struct Admission {
    state: Arc<Mutex<AdmissionState>>,
    grouped: bool,
}

impl Admission {
    fn enter(state: &Arc<Mutex<AdmissionState>>, direct_limit: usize) -> Self {
        let mut counts = state.lock().unwrap();
        // Keep admitting to the queue while its writes are outstanding.
        let grouped = counts.grouped > 0 || counts.direct >= direct_limit;
        if grouped {
            counts.grouped += 1;
        } else {
            counts.direct += 1;
        }
        Self {
            state: state.clone(),
            grouped,
        }
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        let mut counts = self.state.lock().unwrap();
        if self.grouped {
            counts.grouped -= 1;
        } else {
            counts.direct -= 1;
        }
    }
}

impl GroupWriter {
    pub(crate) fn start(pool: AnyPool, backend: Backend, adaptive: bool) -> Self {
        let (sender, receiver) = mpsc::channel(QUEUE_CAPACITY);
        let direct_limit = pool.options().get_max_connections() as usize;
        tokio::spawn(run(pool, receiver, backend));
        Self {
            sender,
            admission: adaptive.then(|| Arc::new(Mutex::new(AdmissionState::default()))),
            direct_limit,
        }
    }

    async fn insert<T, F>(&self, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(&'c mut AnyConnection) -> ModelInsert<'c, T> + Send + 'static,
    {
        let admission = self
            .admission
            .as_ref()
            .map(|state| Admission::enter(state, self.direct_limit));
        if matches!(&admission, Some(admission) if !admission.grouped) {
            let mut conn = crate::pool()?.acquire().await.map_err(internal)?;
            return operation(&mut conn).await;
        }
        let (reply, result) = oneshot::channel();
        self.sender
            .send(PendingInsert {
                operation: Box::new(move |conn| {
                    let inserted = operation(conn);
                    Box::pin(async move { inserted.await.map(|model| Box::new(model) as Value) })
                }),
                reply,
                admission,
            })
            .await
            .map_err(|_| writer_stopped())?;
        let value = result.await.map_err(|_| writer_stopped())??;
        value.downcast::<T>().map(|model| *model).map_err(|_| {
            internal(std::io::Error::other(
                "Group writer returned an unexpected model",
            ))
        })
    }
}

type ModelInsert<'c, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'c>>;

/// Check whether an insert can use the process-wide group commit queue.
#[doc(hidden)]
pub fn __group_insert_enabled() -> bool {
    crate::pool::group_writer().is_some()
}

/// Execute a generated model insert on the current writer.
#[doc(hidden)]
pub async fn __insert_model<T, F>(operation: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: for<'c> FnOnce(&'c mut AnyConnection) -> ModelInsert<'c, T> + Send + 'static,
{
    if let Some(writer) = crate::pool::group_writer() {
        return writer.insert(operation).await;
    }
    let mut conn = crate::pool()?.acquire().await.map_err(internal)?;
    operation(&mut conn).await
}

async fn run(pool: AnyPool, mut receiver: mpsc::Receiver<PendingInsert>, backend: Backend) {
    let mut last_batch = None;
    while let Some(first) = receiver.recv().await {
        if first.reply.is_closed() {
            continue;
        }
        let mut conn = match pool.acquire().await {
            Ok(conn) => conn,
            Err(error) => {
                let _ = first.reply.send(Err(internal(error)));
                continue;
            }
        };
        let mut group = Vec::with_capacity(MAX_GROUP);
        group.push(first);
        while group.len() < MAX_GROUP {
            match receiver.try_recv() {
                Ok(job) => group.push(job),
                Err(_) => break,
            }
        }
        group.retain(|job| !job.reply.is_closed());
        // A partial burst can gain more from sharing its next flush than
        // from committing immediately. Give it a bounded chance to fill.
        // A lone write waits only if a group just completed and its callers
        // may be submitting follow-up writes.
        let continuing_burst =
            last_batch.is_some_and(|time: Instant| time.elapsed() < MYSQL_BATCH_WAIT);
        if backend == Backend::MySql
            && !group.is_empty()
            && group.len() < MYSQL_BATCH_TARGET
            && (group.len() >= 2 || continuing_burst)
        {
            let deadline = Instant::now() + MYSQL_BATCH_WAIT;
            while group.len() < MYSQL_BATCH_TARGET {
                match timeout_at(deadline, receiver.recv()).await {
                    Ok(Some(job)) if !job.reply.is_closed() => group.push(job),
                    Ok(Some(_)) => continue,
                    _ => break,
                }
            }
            group.retain(|job| !job.reply.is_closed());
        }
        if group.len() == 1 {
            let PendingInsert {
                operation,
                reply,
                admission,
            } = group.pop().expect("one queued insert");
            let result = operation(&mut conn).await;
            drop(admission);
            let _ = reply.send(result);
            last_batch = None;
        } else if !group.is_empty() {
            if commit_group(&mut conn, group).await {
                last_batch = Some(Instant::now());
            } else {
                last_batch = None;
                conn.close_on_drop();
            }
        }
    }
}

// A false result asks the caller to discard the connection. SQLite triggers
// and InnoDB deadlocks can roll back the transaction on the server side.
async fn commit_group(conn: &mut AnyConnection, group: Vec<PendingInsert>) -> bool {
    let mut tx = match conn.begin().await {
        Ok(tx) => tx,
        Err(error) => {
            let error = Arc::new(error);
            for job in group {
                let _ = job.reply.send(Err(internal(error.clone())));
            }
            return false;
        }
    };
    let mut completed = Vec::with_capacity(group.len());
    let mut pending = group.into_iter();
    let mut transaction_error = None;
    while let Some(PendingInsert {
        operation,
        reply,
        admission,
    }) = pending.next()
    {
        if reply.is_closed() {
            continue;
        }
        match insert_with_savepoint(&mut tx, operation).await {
            Ok(result) => completed.push((reply, result, admission)),
            Err(error) => {
                completed.push((reply, Err(internal(error.clone())), admission));
                transaction_error = Some(error);
                break;
            }
        }
    }
    let (outcome, reusable) = match transaction_error {
        Some(error) => {
            let _ = tx.rollback().await;
            (Err(error), false)
        }
        None => {
            let outcome = tx.commit().await.map_err(Arc::new);
            let reusable = outcome.is_ok();
            (outcome, reusable)
        }
    };
    for (reply, result, admission) in completed {
        let result = result.and_then(|value| match &outcome {
            Ok(()) => Ok(value),
            Err(error) => Err(internal(error.clone())),
        });
        drop(admission);
        let _ = reply.send(result);
    }
    if let Err(error) = outcome {
        for job in pending {
            let _ = job.reply.send(Err(internal(error.clone())));
        }
    }
    reusable
}

async fn insert_with_savepoint(
    conn: &mut AnyConnection,
    operation: Operation,
) -> Result<InsertResult, Arc<sqlx::Error>> {
    conn.execute(SAVEPOINT).await.map_err(Arc::new)?;
    let result = operation(conn).await;
    if result.is_err() {
        conn.execute(ROLLBACK).await.map_err(Arc::new)?;
    }
    conn.execute(RELEASE).await.map_err(Arc::new)?;
    Ok(result)
}

fn writer_stopped() -> AppError {
    internal(std::io::Error::other("Group writer stopped"))
}

fn internal(error: impl std::error::Error + Send + Sync + 'static) -> AppError {
    AppError::Internal(Box::new(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_admission_resumes_direct_writes_after_the_queue_drains() {
        let state = Arc::new(Mutex::new(AdmissionState::default()));
        let first = Admission::enter(&state, 2);
        let second = Admission::enter(&state, 2);
        assert!(!first.grouped && !second.grouped);

        let overflow = Admission::enter(&state, 2);
        assert!(overflow.grouped);
        drop(first);
        drop(second);

        let follower = Admission::enter(&state, 2);
        assert!(follower.grouped);
        drop(overflow);
        drop(follower);
        assert!(!Admission::enter(&state, 2).grouped);
    }
}
