//! Shadow read API: axum over SQLite.
//!
//! The keeper writes the tables in `schema.sql`; this crate only reads them
//! (except `seed-demo`, which writes rows marked `source = 'demo'`).

pub mod db;
pub mod error;
pub mod routes;
pub mod seed;

pub use db::{open_file, open_memory, Db};
pub use routes::router;
