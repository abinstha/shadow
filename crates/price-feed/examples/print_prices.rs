//! Print SOL/BTC/ETH from every source side by side.
//! Hermes runs only when PYTH_HERMES_API_KEY is set.
//!
//! cargo run -p price-feed --example print_prices

use std::time::{SystemTime, UNIX_EPOCH};

use price_feed::{
    build, env_keys, PriceError, PriceSource, Quote, SourceKind, ASSETS, ASSET_SYMBOLS,
};

fn lookup(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

async fn fetch(kind: SourceKind) -> Result<[Quote; ASSETS], PriceError> {
    let source = build(kind, &lookup)?;
    source.latest().await
}

fn fmt_price(p: u64) -> String {
    format!("{}.{:08}", p / 100_000_000, p % 100_000_000)
}

#[tokio::main]
async fn main() {
    let now = match SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())
        .and_then(|d| i64::try_from(d.as_secs()).map_err(|e| e.to_string()))
    {
        Ok(t) => t,
        Err(e) => {
            eprintln!("system clock error: {e}");
            std::process::exit(1);
        }
    };
    let mut kinds = vec![SourceKind::PythOnchain, SourceKind::CoinGecko];
    if lookup(env_keys::PYTH_HERMES_API_KEY).is_some() {
        kinds.insert(1, SourceKind::PythHermes);
    } else {
        println!(
            "pyth-hermes: skipped ({} not set)",
            env_keys::PYTH_HERMES_API_KEY
        );
    }
    println!("now (unix): {now}");
    println!(
        "{:<13} {:<8} {:>22} {:>12} {:>8}",
        "source", "asset", "price_1e8 (USD)", "publish_time", "age_s"
    );
    let mut failed = false;
    for kind in kinds {
        match fetch(kind).await {
            Ok(quotes) => {
                for (q, sym) in quotes.iter().zip(ASSET_SYMBOLS) {
                    println!(
                        "{:<13} {:<8} {:>22} {:>12} {:>8}",
                        q.source,
                        sym,
                        fmt_price(q.price_1e8),
                        q.publish_time,
                        now - q.publish_time
                    );
                }
            }
            Err(e) => {
                failed = true;
                println!("{:<13} ERROR: {e}", kind.name());
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
