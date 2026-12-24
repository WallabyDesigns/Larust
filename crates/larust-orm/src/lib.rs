//! `QueryBuilder` + a process-wide connection pool over `sqlx` (SQLite or
//! MySQL, chosen at runtime by `DATABASE_URL` - see `pool::Backend`), plus
//! a minimal migration runner. `#[derive(Model)]` (in `larust-macros`)
//! generates the CRUD methods that use these.

mod config;
mod factory;
mod group_commit;
mod introspect;
mod migrate;
mod model;
mod pool;
mod query_builder;
mod repository;
#[cfg(any(feature = "mysql", feature = "postgres"))]
mod server_reads;

pub use config::{ConnectionConfig, DatabaseConnections, Driver};
pub use factory::{Factory, FactoryBuilder};
#[doc(hidden)]
pub use group_commit::{__group_insert_enabled, __insert_model};
pub use introspect::table_names;
pub use migrate::fresh as migrate_fresh;
pub use migrate::run as migrate;
pub use model::Model;
pub use pool::{
    backend, connect, ensure_backend, normalize_sqlite_url, placeholder, pool, read_pool,
    with_pool_override, Backend,
};
pub use query_builder::{BindValue, Op, Order, QueryBuilder, SoftDeletes};
pub use repository::AnyRepository;

pub use sqlx;

#[cfg(feature = "sqlite")]
pub mod sqlite_reads;
