//! SQLite connection handling.
//!
//! One connection behind a mutex. Queries run on the blocking thread pool so
//! they never stall the async runtime. Good enough for a hackathon read API.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;

use crate::error::ApiError;

/// The schema. Idempotent (`CREATE ... IF NOT EXISTS`).
pub const SCHEMA_SQL: &str = include_str!("../schema.sql");

/// How long a query waits for the keeper's write lock before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn new(conn: Connection) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
        }
    }

    /// Run `f` with the connection on the blocking pool.
    pub async fn run<T, F>(&self, f: F) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, ApiError> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .map_err(|_| ApiError::Internal("database mutex poisoned".into()))?;
            f(&mut guard)
        })
        .await
        .map_err(|e| ApiError::Internal(format!("database task failed: {e}")))?
    }
}

/// Apply per-connection settings and create the schema if missing.
fn prepare(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.execute_batch(SCHEMA_SQL)
}

/// Open (or create) the DB file, switch it to WAL so the keeper can write
/// while the API reads, and create the schema.
pub fn open_file(path: &Path) -> Result<Connection, String> {
    let conn = Connection::open(path)
        .map_err(|e| format!("open sqlite db {}: {e}", path.display()))?;
    let mode: String = conn
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(|e| format!("set journal_mode=WAL on {}: {e}", path.display()))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(format!(
            "sqlite db {} refused WAL mode (journal_mode = {mode})",
            path.display()
        ));
    }
    prepare(&conn).map_err(|e| format!("create schema in {}: {e}", path.display()))?;
    Ok(conn)
}

/// In-memory DB with the schema (tests).
pub fn open_memory() -> Result<Connection, String> {
    let conn = Connection::open_in_memory().map_err(|e| format!("open in-memory db: {e}"))?;
    prepare(&conn).map_err(|e| format!("create schema in memory: {e}"))?;
    Ok(conn)
}

/// A u64 column stored as SQLite INTEGER (i64). A negative value breaks the
/// schema contract and is an error, never clamped.
pub fn as_u64(v: i64, what: &str) -> Result<u64, ApiError> {
    u64::try_from(v).map_err(|_| ApiError::Internal(format!("{what} is negative in db: {v}")))
}
