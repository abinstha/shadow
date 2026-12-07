//! Live network tests. Run with: cargo test -p price-feed -- --ignored

use price_feed::{build, PriceSource, SourceKind, ASSETS};

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

async fn check(kind: SourceKind) {
    let source = build(kind, &env).expect("build source");
    let quotes = source.latest().await.expect("latest");
    assert_eq!(quotes.len(), ASSETS);
    for q in quotes {
        assert!(q.price_1e8 > 0);
        assert!(q.publish_time > 1_700_000_000);
        assert_eq!(q.source, kind.name());
    }
    // Sanity order: BTC > ETH > SOL in USD.
    assert!(quotes[1].price_1e8 > quotes[2].price_1e8);
    assert!(quotes[2].price_1e8 > quotes[0].price_1e8);
}

#[tokio::test]
#[ignore = "network: Solana mainnet RPC"]
async fn live_pyth_onchain() {
    check(SourceKind::PythOnchain).await;
}

#[tokio::test]
#[ignore = "network: CoinGecko"]
async fn live_coingecko() {
    check(SourceKind::CoinGecko).await;
}

#[tokio::test]
#[ignore = "network: Pyth Hermes; needs PYTH_HERMES_API_KEY"]
async fn live_pyth_hermes() {
    check(SourceKind::PythHermes).await;
}
