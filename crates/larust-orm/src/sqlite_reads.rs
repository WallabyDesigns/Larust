//! Dedicated blocking workers for file-backed SQLite reads.
//!
//! Each worker owns a read-only connection. A complete operation runs on that
//! thread, and only its owned result crosses back to the async runtime.

use async_channel::{bounded, Sender};
use larust_core::AppError;
pub use rusqlite;
use rusqlite::{Connection, OpenFlags};
use std::{io, path::Path, time::Duration};
use tokio::sync::oneshot;

pub(crate) mod rows;

type Job = Box<dyn FnOnce(&Connection) + Send>;

/// An in-progress JSON array. Serialize each projected record with
/// [push](Self::push) while its SQLite row is still borrowed.
pub struct JsonArray {
    bytes: Vec<u8>,
}

impl JsonArray {
    pub(crate) fn new() -> Self {
        Self { bytes: vec![b'['] }
    }

    pub fn push(&mut self, value: &impl serde::Serialize) -> Result<(), AppError> {
        let len = self.bytes.len();
        if len > 1 {
            self.bytes.push(b',');
        }
        if let Err(error) = serde_json::to_writer(&mut self.bytes, value) {
            self.bytes.truncate(len);
            return Err(internal(error));
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.bytes.push(b']');
        self.bytes
    }
}

/// A bounded pool for custom SQLite queries whose callers need the result of a
/// whole query at once. Each connection has its own prepared-statement cache.
#[derive(Clone)]
pub struct SqliteReadPool {
    sender: Sender<Job>,
}

impl SqliteReadPool {
    /// Open a pool on an existing database file. Create it once at startup,
    /// after the application's writer has opened the database and set WAL mode.
    /// Normal autocommit reads see the latest committed data.
    pub async fn open(path: impl AsRef<Path>, readers: usize) -> Result<Self, AppError> {
        if !(1..=32).contains(&readers) {
            return Err(AppError::Config(Box::new(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SQLite read worker count must be between 1 and 32",
            ))));
        }
        let path = path.as_ref().to_path_buf();
        tokio::task::spawn_blocking(move || {
            if !std::fs::metadata(&path).map_err(internal)?.is_file() {
                return Err(AppError::Config(Box::new(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "SQLite read workers require an existing database file",
                ))));
            }
            let (sender, receiver) = bounded::<Job>(readers * 8);
            for _ in 0..readers {
                let conn = Connection::open_with_flags(
                    &path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .map_err(internal)?;
                conn.busy_timeout(Duration::from_secs(5))
                    .map_err(internal)?;
                conn.pragma_update(None, "query_only", true)
                    .map_err(internal)?;
                let receiver = receiver.clone();
                std::thread::Builder::new()
                    .name("larust-sqlite-reader".into())
                    .spawn(move || {
                        while let Ok(job) = receiver.recv_blocking() {
                            job(&conn);
                        }
                    })
                    .map_err(internal)?;
            }
            Ok(Self { sender })
        })
        .await
        .map_err(internal)?
    }

    /// Run a read operation on one worker and return an owned result.
    ///
    /// Bind application inputs as statement parameters. Use this pool outside
    /// transactions and task-local SQLx pool overrides. The worker uses a
    /// separate connection and can only see committed writes. Dropping the
    /// future skips a queued operation when possible. A read already executing
    /// on a worker may finish in the background.
    pub async fn read<T, F>(&self, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    {
        let (reply, result) = oneshot::channel();
        let job: Job = Box::new(move |conn| {
            if !reply.is_closed() {
                let value = operation(conn);
                // Prevent a manually opened transaction from leaking its
                // snapshot into the next request on this connection.
                let value = if conn.is_autocommit() {
                    value
                } else {
                    conn.execute_batch("ROLLBACK").map_err(internal).and(value)
                };
                let _ = reply.send(value);
            }
        });
        self.sender.send(job).await.map_err(|_| {
            internal(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "SQLite read workers stopped",
            ))
        })?;
        result.await.map_err(internal)?
    }
}

fn internal(error: impl std::error::Error + Send + Sync + 'static) -> AppError {
    AppError::Internal(Box::new(error))
}
