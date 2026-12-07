//! house-bot: disclosed house liquidity for Shadow rounds. See README.md.

use std::process::ExitCode;

fn main() -> ExitCode {
    let filter = match std::env::var("RUST_LOG") {
        Err(_) => tracing_subscriber::EnvFilter::new("info"),
        Ok(v) => match tracing_subscriber::EnvFilter::try_new(&v) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("house-bot: invalid RUST_LOG {v:?}: {e}");
                return ExitCode::from(2);
            }
        },
    };
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cfg = match house_bot::config::from_env() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("house-bot config: {e}");
            return ExitCode::from(2);
        }
    };
    let mut bot = match house_bot::bot::Bot::start(cfg) {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("house-bot start: {e}");
            return ExitCode::FAILURE;
        }
    };
    match bot.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("house-bot stopped: {e}");
            ExitCode::FAILURE
        }
    }
}
