//! `api` binary.
//!
//! - `cargo run -p api`            serve the read API
//! - `cargo run -p api -- seed-demo` write demo rows (source = 'demo')
//!
//! Env: `API_ADDR` (default 127.0.0.1:8787), `SHADOW_DB` (default ./shadow.sqlite).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use api::{open_file, router, seed, Db};

const DEFAULT_ADDR: &str = "127.0.0.1:8787";
const DEFAULT_DB: &str = "./shadow.sqlite";

fn env_or(key: &str, default: &str) -> Result<String, String> {
    match std::env::var(key) {
        Ok(v) => Ok(v),
        Err(std::env::VarError::NotPresent) => Ok(default.to_string()),
        Err(e) => Err(format!("env {key}: {e}")),
    }
}

fn main() -> ExitCode {
    // RUST_LOG unset -> "info"; RUST_LOG set but invalid -> exit with error.
    let filter = match std::env::var("RUST_LOG") {
        Err(std::env::VarError::NotPresent) => tracing_subscriber::EnvFilter::new("info"),
        _ => match tracing_subscriber::EnvFilter::try_from_default_env() {
            Ok(f) => f,
            Err(e) => {
                eprintln!("invalid RUST_LOG: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    tracing_subscriber::fmt().with_env_filter(filter).init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let db_path = PathBuf::from(env_or("SHADOW_DB", DEFAULT_DB)?);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => serve(db_path),
        [cmd] if cmd == "seed-demo" => {
            let mut conn = open_file(&db_path)?;
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| format!("system clock before 1970: {e}"))?;
            let now = i64::try_from(now.as_secs()).map_err(|_| "system clock out of i64".to_string())?;
            let s = seed::seed_demo(&mut conn, now)?;
            tracing::info!(db = %db_path.display(), ?s, "seeded demo data");
            Ok(())
        }
        other => Err(format!(
            "unknown arguments {other:?}; usage: api [seed-demo]"
        )),
    }
}

fn serve(db_path: PathBuf) -> Result<(), String> {
    let addr: SocketAddr = env_or("API_ADDR", DEFAULT_ADDR)?
        .parse()
        .map_err(|e| format!("API_ADDR: {e}"))?;
    let conn = open_file(&db_path)?;
    let app = router(Db::new(conn));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| format!("bind {addr}: {e}"))?;
        tracing::info!(%addr, db = %db_path.display(), "api listening");
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                if let Err(e) = tokio::signal::ctrl_c().await {
                    tracing::error!("ctrl-c handler: {e}");
                }
            })
            .await
            .map_err(|e| format!("serve: {e}"))
    })
}
