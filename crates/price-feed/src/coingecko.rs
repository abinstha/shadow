//! CoinGecko simple price API (no key). Prices are parsed from the JSON
//! number text, so there is no float rounding.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::convert::decimal_to_1e8;
use crate::{read_body, PriceError, PriceSource, Quote, ASSETS, ASSET_SYMBOLS};

pub const NAME: &str = "coingecko";
pub const DEFAULT_URL: &str = "https://api.coingecko.com/api/v3/simple/price?ids=solana,bitcoin,ethereum&vs_currencies=usd&include_last_updated_at=true";

/// CoinGecko coin ids, in `[SOL, BTC, ETH]` order.
pub const COIN_IDS: [&str; ASSETS] = ["solana", "bitcoin", "ethereum"];

#[derive(Debug, Clone)]
pub struct CoinGecko {
    url: String,
    client: reqwest::Client,
}

impl CoinGecko {
    pub fn new(url: String) -> Result<Self, PriceError> {
        Ok(Self {
            url,
            client: crate::http_client(NAME)?,
        })
    }
}

impl PriceSource for CoinGecko {
    async fn latest(&self) -> Result<[Quote; ASSETS], PriceError> {
        let resp = self.client.get(&self.url).send().await;
        let body = read_body(NAME, &self.url, resp).await?;
        parse_response(&body)
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

#[derive(Deserialize)]
struct Entry {
    usd: Box<RawValue>,
    last_updated_at: i64,
}

fn parse_err(detail: impl Into<String>) -> PriceError {
    PriceError::Parse {
        source_name: NAME,
        detail: detail.into(),
    }
}

/// Parse a `/simple/price` response body.
pub fn parse_response(body: &str) -> Result<[Quote; ASSETS], PriceError> {
    let map: HashMap<String, Entry> =
        serde_json::from_str(body).map_err(|e| parse_err(format!("body: {e}")))?;
    let mut quotes = [Quote {
        price_1e8: 0,
        publish_time: 0,
        source: NAME,
    }; ASSETS];
    for (i, coin) in COIN_IDS.iter().enumerate() {
        let asset = ASSET_SYMBOLS[i];
        let entry = map
            .get(*coin)
            .ok_or_else(|| parse_err(format!("{asset}: coin {coin:?} missing from response")))?;
        // RawValue keeps the exact JSON number text, e.g. "57.58".
        let price_1e8 = decimal_to_1e8(asset, entry.usd.get())?;
        quotes[i] = Quote {
            price_1e8,
            publish_time: entry.last_updated_at,
            source: NAME,
        };
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../fixtures/coingecko_simple_price.json");

    #[test]
    fn fixture_parses_exactly() {
        // fixture: solana 57.58, bitcoin 44650, ethereum 1404.93 (Dec 5 2026).
        let q = parse_response(FIXTURE).unwrap();
        assert_eq!(q[0].price_1e8, 5_758_000_000);
        assert_eq!(q[1].price_1e8, 4_465_000_000_000);
        assert_eq!(q[2].price_1e8, 140_493_000_000);
        assert_eq!(q.map(|x| x.publish_time), [1_796_451_385; 3]);
        assert!(q.iter().all(|x| x.source == "coingecko"));
    }

    #[test]
    fn float_trap_values_are_exact() {
        // As f64, 4.35 * 1e8 = 434999999.99999994 and 0.29 * 1e8 = 28999999.999999996,
        // so a float cast would truncate them one unit low.
        let body = r#"{"solana":{"usd":4.35,"last_updated_at":1},"bitcoin":{"usd":0.29,"last_updated_at":2},"ethereum":{"usd":8.2,"last_updated_at":3}}"#;
        let q = parse_response(body).unwrap();
        assert_eq!(
            q.map(|x| x.price_1e8),
            [435_000_000, 29_000_000, 820_000_000]
        );
        assert_eq!(q.map(|x| x.publish_time), [1, 2, 3]);
    }

    #[test]
    fn missing_coin_and_bad_numbers_are_errors() {
        let e = parse_response(r#"{"solana":{"usd":1,"last_updated_at":1}}"#).unwrap_err();
        assert!(e.to_string().contains("bitcoin"), "{e}");
        let body = r#"{"solana":{"usd":1.2e-5,"last_updated_at":1},"bitcoin":{"usd":1,"last_updated_at":1},"ethereum":{"usd":1,"last_updated_at":1}}"#;
        assert!(parse_response(body).is_err());
        let body = r#"{"solana":{"usd":0,"last_updated_at":1},"bitcoin":{"usd":1,"last_updated_at":1},"ethereum":{"usd":1,"last_updated_at":1}}"#;
        let e = parse_response(body).unwrap_err();
        assert!(matches!(e, PriceError::NonPositivePrice { .. }), "{e}");
        let body = r#"{"solana":{"usd":"57.5","last_updated_at":1},"bitcoin":{"usd":1,"last_updated_at":1},"ethereum":{"usd":1,"last_updated_at":1}}"#;
        assert!(
            parse_response(body).is_err(),
            "string price must be rejected"
        );
        let body = r#"{"solana":{"usd":-57.5,"last_updated_at":1},"bitcoin":{"usd":1,"last_updated_at":1},"ethereum":{"usd":1,"last_updated_at":1}}"#;
        assert!(parse_response(body).is_err());
    }
}
