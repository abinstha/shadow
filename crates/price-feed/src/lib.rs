//! Switchable SOL/USD, BTC/USD, ETH/USD price source for Shadow.
//!
//! Every source returns three [`Quote`]s in the order of [`ASSETS`]
//! (`[SOL, BTC, ETH]`), with the price at scale 1e8 (exponent -8).
//! The source is chosen by the `PRICE_SOURCE` environment value. There is
//! no automatic fallback between sources: a failing source is an error.

use std::future::Future;
use std::time::Duration;

pub mod coingecko;
pub mod convert;
pub mod pyth_hermes;
pub mod pyth_onchain;

pub use coingecko::CoinGecko;
pub use pyth_hermes::PythHermes;
pub use pyth_onchain::PythOnchain;

/// Number of assets. Matches `index-math::ASSETS`.
pub const ASSETS: usize = 3;

/// Asset symbols in the fixed order used by every source.
pub const ASSET_SYMBOLS: [&str; ASSETS] = ["SOL/USD", "BTC/USD", "ETH/USD"];

/// Price scale: every `Quote::price_1e8` is the USD price times 1e8.
pub const PRICE_SCALE_EXPO: i32 = -8;

/// HTTP timeout for every source request. A timeout surfaces as `PriceError::Http`.
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// One asset price from one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quote {
    /// USD price at scale 1e8. Always > 0.
    pub price_1e8: u64,
    /// Unix seconds when the source published this price.
    pub publish_time: i64,
    /// Name of the source, equal to `PriceSource::name()`.
    pub source: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum PriceError {
    #[error("config: {0}")]
    Config(String),
    #[error("{source_name}: http request to {url} failed: {err}")]
    Http {
        source_name: &'static str,
        url: String,
        err: reqwest::Error,
    },
    #[error("{source_name}: http status {status} from {url}: {body}")]
    HttpStatus {
        source_name: &'static str,
        url: String,
        status: u16,
        body: String,
    },
    #[error("{source_name}: rpc error {code}: {message}")]
    Rpc {
        source_name: &'static str,
        code: i64,
        message: String,
    },
    #[error("{source_name}: cannot parse response: {detail}")]
    Parse {
        source_name: &'static str,
        detail: String,
    },
    #[error("{asset}: non-positive price {price} (expo {expo})")]
    NonPositivePrice {
        asset: &'static str,
        price: i64,
        expo: i32,
    },
    #[error(
        "{asset}: confidence interval too wide: conf {conf} > 0.5% of price {price} (expo {expo})"
    )]
    ConfidenceTooWide {
        asset: &'static str,
        price: i64,
        conf: u64,
        expo: i32,
    },
    #[error("{asset}: price {value} with expo {expo} is not exact at scale 1e8")]
    Inexact {
        asset: &'static str,
        value: String,
        expo: i32,
    },
    #[error("{asset}: overflow converting price {value} (expo {expo}) to scale 1e8")]
    Overflow {
        asset: &'static str,
        value: String,
        expo: i32,
    },
}

/// A source of the latest `[SOL, BTC, ETH]` USD prices.
///
/// Implementations write `async fn latest`; the trait spells out the
/// `Send` bound so a caller can move the future into `tokio::spawn`.
pub trait PriceSource {
    fn latest(&self) -> impl Future<Output = Result<[Quote; ASSETS], PriceError>> + Send;
    fn name(&self) -> &'static str;
}

/// Which source `PRICE_SOURCE` selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    PythOnchain,
    PythHermes,
    CoinGecko,
}

impl SourceKind {
    pub const fn name(self) -> &'static str {
        match self {
            SourceKind::PythOnchain => pyth_onchain::NAME,
            SourceKind::PythHermes => pyth_hermes::NAME,
            SourceKind::CoinGecko => coingecko::NAME,
        }
    }

    pub fn parse(value: &str) -> Result<Self, PriceError> {
        match value {
            pyth_onchain::NAME => Ok(SourceKind::PythOnchain),
            pyth_hermes::NAME => Ok(SourceKind::PythHermes),
            coingecko::NAME => Ok(SourceKind::CoinGecko),
            other => Err(PriceError::Config(format!(
                "unknown PRICE_SOURCE {other:?}; expected one of {:?}, {:?}, {:?}",
                pyth_onchain::NAME,
                pyth_hermes::NAME,
                coingecko::NAME
            ))),
        }
    }
}

/// The source chosen at startup. Dispatches to exactly one implementation.
#[derive(Debug, Clone)]
pub enum AnySource {
    PythOnchain(PythOnchain),
    PythHermes(PythHermes),
    CoinGecko(CoinGecko),
}

impl PriceSource for AnySource {
    async fn latest(&self) -> Result<[Quote; ASSETS], PriceError> {
        match self {
            AnySource::PythOnchain(s) => s.latest().await,
            AnySource::PythHermes(s) => s.latest().await,
            AnySource::CoinGecko(s) => s.latest().await,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            AnySource::PythOnchain(s) => s.name(),
            AnySource::PythHermes(s) => s.name(),
            AnySource::CoinGecko(s) => s.name(),
        }
    }
}

/// Environment keys read by [`from_env`].
pub mod env_keys {
    /// `coingecko` (default) | `pyth-onchain` | `pyth-hermes`.
    pub const PRICE_SOURCE: &str = "PRICE_SOURCE";
    /// Solana mainnet RPC URL for `pyth-onchain`. Default: public mainnet RPC.
    pub const PYTH_RPC_URL: &str = "PYTH_RPC_URL";
    /// Required for `pyth-hermes`. Sent as `Authorization: Bearer <key>`.
    pub const PYTH_HERMES_API_KEY: &str = "PYTH_HERMES_API_KEY";
    /// Hermes base URL for `pyth-hermes`. Default: `pyth_hermes::DEFAULT_BASE_URL`.
    pub const PYTH_HERMES_URL: &str = "PYTH_HERMES_URL";
}

/// Build the source chosen by `PRICE_SOURCE` (default `coingecko`).
///
/// An unknown value or a missing required key is an error. This never
/// picks a different source than the one configured.
pub fn from_env() -> Result<AnySource, PriceError> {
    from_lookup(|key| std::env::var(key).ok())
}

/// Same as [`from_env`], reading values through `lookup`. Used by tests.
pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<AnySource, PriceError> {
    let kind = match lookup(env_keys::PRICE_SOURCE) {
        // Default is CoinGecko: on Dec 5 the Pyth on-chain BTC and ETH accounts
        // were 2,779 s and 34,706 s old (examples/print_prices), so pyth-onchain
        // fails the 120 s price-age rule.
        None => SourceKind::CoinGecko,
        Some(v) => SourceKind::parse(v.trim())?,
    };
    build(kind, &lookup)
}

/// Build a specific source, reading its settings through `lookup`.
pub fn build(
    kind: SourceKind,
    lookup: &impl Fn(&str) -> Option<String>,
) -> Result<AnySource, PriceError> {
    match kind {
        SourceKind::PythOnchain => {
            let url = non_empty(lookup, env_keys::PYTH_RPC_URL)?
                .unwrap_or_else(|| pyth_onchain::DEFAULT_RPC_URL.to_string());
            Ok(AnySource::PythOnchain(PythOnchain::new(url)?))
        }
        SourceKind::PythHermes => {
            let key = non_empty(lookup, env_keys::PYTH_HERMES_API_KEY)?.ok_or_else(|| {
                PriceError::Config(format!(
                    "PRICE_SOURCE=pyth-hermes needs {} (Hermes returns HTTP 401 without it)",
                    env_keys::PYTH_HERMES_API_KEY
                ))
            })?;
            let url = non_empty(lookup, env_keys::PYTH_HERMES_URL)?
                .unwrap_or_else(|| pyth_hermes::DEFAULT_BASE_URL.to_string());
            Ok(AnySource::PythHermes(PythHermes::new(url, key)?))
        }
        SourceKind::CoinGecko => Ok(AnySource::CoinGecko(CoinGecko::new(
            coingecko::DEFAULT_URL.to_string(),
        )?)),
    }
}

/// `None` when unset; error when set but blank (a blank value is a config mistake).
fn non_empty(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &str,
) -> Result<Option<String>, PriceError> {
    match lookup(key) {
        None => Ok(None),
        Some(v) if v.trim().is_empty() => {
            Err(PriceError::Config(format!("{key} is set but empty")))
        }
        Some(v) => Ok(Some(v.trim().to_string())),
    }
}

pub(crate) fn http_client(source_name: &'static str) -> Result<reqwest::Client, PriceError> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .user_agent("shadow-price-feed/0.1")
        .build()
        .map_err(|err| PriceError::Http {
            source_name,
            url: String::from("(client build)"),
            err,
        })
}

/// Read a response body; a non-2xx status is an error that carries the body.
pub(crate) async fn read_body(
    source_name: &'static str,
    url: &str,
    resp: Result<reqwest::Response, reqwest::Error>,
) -> Result<String, PriceError> {
    let resp = resp.map_err(|err| PriceError::Http {
        source_name,
        url: url.to_string(),
        err,
    })?;
    let status = resp.status();
    let body = resp.text().await.map_err(|err| PriceError::Http {
        source_name,
        url: url.to_string(),
        err,
    })?;
    if !status.is_success() {
        let mut body = body;
        body.truncate(500);
        return Err(PriceError::HttpStatus {
            source_name,
            url: url.to_string(),
            status: status.as_u16(),
            body,
        });
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn default_is_coingecko() {
        let s = from_lookup(lookup(&[])).unwrap();
        assert_eq!(s.name(), "coingecko");
    }

    #[test]
    fn selects_each_source() {
        let s = from_lookup(lookup(&[("PRICE_SOURCE", "coingecko")])).unwrap();
        assert_eq!(s.name(), "coingecko");
        let s = from_lookup(lookup(&[("PRICE_SOURCE", "pyth-onchain")])).unwrap();
        assert_eq!(s.name(), "pyth-onchain");
        let s = from_lookup(lookup(&[
            ("PRICE_SOURCE", "pyth-hermes"),
            ("PYTH_HERMES_API_KEY", "k"),
        ]))
        .unwrap();
        assert_eq!(s.name(), "pyth-hermes");
    }

    #[test]
    fn unknown_source_is_error() {
        let err = from_lookup(lookup(&[("PRICE_SOURCE", "binance")])).unwrap_err();
        assert!(err.to_string().contains("unknown PRICE_SOURCE"), "{err}");
    }

    #[test]
    fn hermes_without_key_is_error_not_fallback() {
        let err = from_lookup(lookup(&[("PRICE_SOURCE", "pyth-hermes")])).unwrap_err();
        assert!(err.to_string().contains("PYTH_HERMES_API_KEY"), "{err}");
        let err = from_lookup(lookup(&[
            ("PRICE_SOURCE", "pyth-hermes"),
            ("PYTH_HERMES_API_KEY", "  "),
        ]))
        .unwrap_err();
        assert!(err.to_string().contains("empty"), "{err}");
    }

    #[test]
    fn empty_source_value_is_error() {
        let err = from_lookup(lookup(&[("PRICE_SOURCE", "")])).unwrap_err();
        assert!(err.to_string().contains("unknown PRICE_SOURCE"), "{err}");
    }
}
