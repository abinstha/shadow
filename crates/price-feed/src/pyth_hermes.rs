//! Pyth Hermes HTTP API. Needs an API key, sent as `Authorization: Bearer <key>`.
//!
//! Response schema source: pyth-crosschain `apps/hermes/server/src/api/types.rs`
//! (`PriceUpdate`, `ParsedPriceUpdate`, `RpcPrice`): `price` and `conf` are
//! decimal strings, `expo` is i32, `publish_time` is unix seconds, and `id` is
//! hex without `0x`.

use serde::Deserialize;

use crate::convert::pyth_to_1e8;
use crate::pyth_onchain::FEED_IDS_HEX;
use crate::{read_body, PriceError, PriceSource, Quote, ASSETS, ASSET_SYMBOLS};

pub const NAME: &str = "pyth-hermes";
/// Base URL from the Pyth docs ("Fetch price updates", Dec 2026).
pub const DEFAULT_BASE_URL: &str = "https://pyth.dourolabs.app/hermes";

#[derive(Clone)]
pub struct PythHermes {
    base_url: String,
    api_key: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for PythHermes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PythHermes")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

impl PythHermes {
    pub fn new(base_url: String, api_key: String) -> Result<Self, PriceError> {
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            client: crate::http_client(NAME)?,
        })
    }

    /// The request URL. It carries no secret, so it is safe to log.
    pub fn url(&self) -> String {
        let ids: Vec<String> = FEED_IDS_HEX
            .iter()
            .map(|id| format!("ids[]=0x{id}"))
            .collect();
        format!(
            "{}/v2/updates/price/latest?{}&parsed=true",
            self.base_url,
            ids.join("&")
        )
    }
}

impl PriceSource for PythHermes {
    async fn latest(&self) -> Result<[Quote; ASSETS], PriceError> {
        let url = self.url();
        let resp = self
            .client
            .get(&url)
            .bearer_auth(&self.api_key)
            .send()
            .await;
        let body = read_body(NAME, &url, resp).await?;
        parse_response(&body)
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

#[derive(Deserialize)]
struct LatestResponse {
    parsed: Option<Vec<ParsedUpdate>>,
}

#[derive(Deserialize)]
struct ParsedUpdate {
    id: String,
    price: RpcPrice,
}

#[derive(Deserialize)]
struct RpcPrice {
    price: String,
    conf: String,
    expo: i32,
    publish_time: i64,
}

fn parse_err(detail: impl Into<String>) -> PriceError {
    PriceError::Parse {
        source_name: NAME,
        detail: detail.into(),
    }
}

/// Parse a `/v2/updates/price/latest?parsed=true` response body.
pub fn parse_response(body: &str) -> Result<[Quote; ASSETS], PriceError> {
    let resp: LatestResponse =
        serde_json::from_str(body).map_err(|e| parse_err(format!("body: {e}")))?;
    let parsed = resp
        .parsed
        .ok_or_else(|| parse_err("response has no `parsed` field"))?;
    let mut quotes = [Quote {
        price_1e8: 0,
        publish_time: 0,
        source: NAME,
    }; ASSETS];
    for (i, want) in FEED_IDS_HEX.iter().enumerate() {
        let asset = ASSET_SYMBOLS[i];
        let mut matches = parsed.iter().filter(|u| {
            let id = u.id.strip_prefix("0x").unwrap_or(&u.id);
            id.eq_ignore_ascii_case(want)
        });
        let update = matches
            .next()
            .ok_or_else(|| parse_err(format!("{asset}: feed {want} missing from response")))?;
        if matches.next().is_some() {
            return Err(parse_err(format!("{asset}: feed {want} appears twice")));
        }
        let p = &update.price;
        let price: i64 = p
            .price
            .parse()
            .map_err(|e| parse_err(format!("{asset}: price {:?}: {e}", p.price)))?;
        let conf: u64 = p
            .conf
            .parse()
            .map_err(|e| parse_err(format!("{asset}: conf {:?}: {e}", p.conf)))?;
        quotes[i] = Quote {
            price_1e8: pyth_to_1e8(asset, price, conf, p.expo)?,
            publish_time: p.publish_time,
            source: NAME,
        };
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written from the Hermes server schema (no API key was available to
    // capture a live response). Values copy the Dec 5 2026 on-chain fixture.
    const FIXTURE: &str = include_str!("../fixtures/pyth_hermes_latest_synthetic.json");

    #[test]
    fn fixture_parses() {
        let q = parse_response(FIXTURE).unwrap();
        assert_eq!(
            q.map(|x| x.price_1e8),
            [5_764_524_863, 4_445_630_000_000, 132_676_192_530]
        );
        assert_eq!(
            q.map(|x| x.publish_time),
            [1_796_451_366, 1_796_450_757, 1_796_425_680]
        );
        assert!(q.iter().all(|x| x.source == "pyth-hermes"));
    }

    #[test]
    fn expo_other_than_minus_8_is_scaled() {
        let body = r#"{"binary":{"encoding":"hex","data":[]},"parsed":[
            {"id":"ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d","price":{"price":"5758","conf":"1","expo":-2,"publish_time":10}},
            {"id":"0xE62DF6C8B4A85FE1A67DB44DC12DE5DB330F7AC66B72DC658AFEDF0F4A415B43","price":{"price":"446500000000000","conf":"0","expo":-10,"publish_time":11}},
            {"id":"ff61491a931112ddf1bd8147cd1b641375f79f5825126d665480874634fd0ace","price":{"price":"1404","conf":"0","expo":0,"publish_time":12}}]}"#;
        let q = parse_response(body).unwrap();
        assert_eq!(
            q.map(|x| x.price_1e8),
            [5_758_000_000, 4_465_000_000_000, 140_400_000_000]
        );
    }

    #[test]
    fn errors_surface() {
        let e =
            parse_response(r#"{"binary":{"encoding":"hex","data":[]},"parsed":[]}"#).unwrap_err();
        assert!(e.to_string().contains("SOL/USD"), "{e}");
        let e = parse_response(r#"{"binary":{"encoding":"hex","data":[]}}"#).unwrap_err();
        assert!(e.to_string().contains("parsed"), "{e}");
        let wide = FIXTURE.replace("\"2373117\"", "\"40000000\"");
        let e = parse_response(&wide).unwrap_err();
        assert!(
            matches!(
                e,
                PriceError::ConfidenceTooWide {
                    asset: "SOL/USD",
                    ..
                }
            ),
            "{e}"
        );
        let neg = FIXTURE.replace("\"5764524863\"", "\"-5764524863\"");
        let e = parse_response(&neg).unwrap_err();
        assert!(matches!(e, PriceError::NonPositivePrice { .. }), "{e}");
    }

    #[test]
    fn debug_redacts_key() {
        let h = PythHermes::new("https://x/".into(), "secret-key".into()).unwrap();
        assert!(!format!("{h:?}").contains("secret-key"));
        assert!(h
            .url()
            .starts_with("https://x/v2/updates/price/latest?ids[]=0xef0d"));
    }
}
