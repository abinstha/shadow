//! Configuration from environment variables. Parsing is pure: it takes a lookup
//! function, so tests do not touch the process environment.

use shadow_client::USDC_ONE;

use crate::decide::Caps;

pub const DEFAULT_MAX_PER_ROUND_USDC: u64 = 100;
pub const DEFAULT_MAX_TOTAL_OPEN_USDC: u64 = 1_000;
pub const DEFAULT_INDEX_ID: u64 = 1;
pub const DEFAULT_POLL_SECS: u64 = 15;
pub const MIN_POLL_SECS: u64 = 10;
pub const MAX_POLL_SECS: u64 = 20;
/// Public Solana devnet. Used only when `SOLANA_DEVNET_RPC` is unset; the bot logs which one it uses.
pub const DEFAULT_RPC: &str = shadow_client::rpc::DEVNET_URL;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Path to the house keypair file. Never the key itself.
    pub keypair_path: String,
    pub rpc_url: String,
    /// True when `SOLANA_DEVNET_RPC` was set (false: the default was used).
    pub rpc_from_env: bool,
    /// `HOUSE_INDEX_ROUNDS=1`: also match index rounds (index `index_id`). Default off.
    pub index_rounds: bool,
    /// Index watched when `index_rounds` is on. Unused otherwise.
    pub index_id: u64,
    pub caps: Caps,
    pub poll_secs: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("HOUSE_KEYPAIR is not set: give the path to the house keypair file")]
    MissingKeypair,
    #[error("{var}={value:?} is not a whole number")]
    NotANumber { var: &'static str, value: String },
    #[error("{var}={value:?} must be 0 or 1")]
    NotAFlag { var: &'static str, value: String },
    #[error("{var}={value} is out of range: {why}")]
    OutOfRange { var: &'static str, value: u64, why: String },
}

fn number(get: &impl Fn(&str) -> Option<String>, var: &'static str, default: u64) -> Result<u64, ConfigError> {
    match get(var) {
        None => Ok(default),
        Some(v) => v
            .trim()
            .parse::<u64>()
            .map_err(|_| ConfigError::NotANumber { var, value: v }),
    }
}

fn whole_usdc(get: &impl Fn(&str) -> Option<String>, var: &'static str, default: u64) -> Result<u64, ConfigError> {
    let whole = number(get, var, default)?;
    if whole == 0 {
        return Err(ConfigError::OutOfRange { var, value: whole, why: "must be at least 1 USDC".into() });
    }
    whole.checked_mul(USDC_ONE).ok_or_else(|| ConfigError::OutOfRange {
        var,
        value: whole,
        why: "overflows u64 base units".into(),
    })
}

pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
    let keypair_path = get("HOUSE_KEYPAIR").map(|v| v.trim().to_string()).unwrap_or_default();
    if keypair_path.is_empty() {
        return Err(ConfigError::MissingKeypair);
    }
    let (rpc_url, rpc_from_env) = match get("SOLANA_DEVNET_RPC") {
        None => (DEFAULT_RPC.to_string(), false),
        Some(v) if v.trim().is_empty() => {
            return Err(ConfigError::OutOfRange {
                var: "SOLANA_DEVNET_RPC",
                value: 0,
                why: "set but empty; unset it to use the public devnet RPC".into(),
            })
        }
        Some(v) => (v.trim().to_string(), true),
    };
    let per_round = whole_usdc(&get, "HOUSE_MAX_PER_ROUND", DEFAULT_MAX_PER_ROUND_USDC)?;
    let total_open = whole_usdc(&get, "HOUSE_MAX_TOTAL_OPEN", DEFAULT_MAX_TOTAL_OPEN_USDC)?;
    let index_rounds = match get("HOUSE_INDEX_ROUNDS").as_deref().map(str::trim) {
        None | Some("0") => false,
        Some("1") => true,
        Some(other) => return Err(ConfigError::NotAFlag { var: "HOUSE_INDEX_ROUNDS", value: other.to_string() }),
    };
    let index_id = number(&get, "HOUSE_INDEX_ID", DEFAULT_INDEX_ID)?;
    let poll_secs = number(&get, "HOUSE_POLL_SECS", DEFAULT_POLL_SECS)?;
    if !(MIN_POLL_SECS..=MAX_POLL_SECS).contains(&poll_secs) {
        return Err(ConfigError::OutOfRange {
            var: "HOUSE_POLL_SECS",
            value: poll_secs,
            why: format!("must be in [{MIN_POLL_SECS}, {MAX_POLL_SECS}]"),
        });
    }
    Ok(Config {
        keypair_path,
        rpc_url,
        rpc_from_env,
        index_rounds,
        index_id,
        caps: Caps { per_round, total_open },
        poll_secs,
    })
}

pub fn from_env() -> Result<Config, ConfigError> {
    from_lookup(|k| std::env::var(k).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let m: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn missing_or_empty_keypair_fails() {
        assert_eq!(parse(&[]), Err(ConfigError::MissingKeypair));
        assert_eq!(parse(&[("HOUSE_KEYPAIR", "  ")]), Err(ConfigError::MissingKeypair));
    }

    #[test]
    fn defaults() {
        let c = parse(&[("HOUSE_KEYPAIR", "/k.json")]).map_err(|e| e.to_string());
        assert_eq!(
            c,
            Ok(Config {
                keypair_path: "/k.json".into(),
                rpc_url: DEFAULT_RPC.into(),
                rpc_from_env: false,
                index_rounds: false,
                index_id: 1,
                caps: Caps { per_round: 100 * USDC_ONE, total_open: 1_000 * USDC_ONE },
                poll_secs: 15,
            })
        );
    }

    #[test]
    fn all_values_from_env() {
        let c = parse(&[
            ("HOUSE_KEYPAIR", "~/h.json"),
            ("SOLANA_DEVNET_RPC", "http://127.0.0.1:8899"),
            ("HOUSE_MAX_PER_ROUND", "50"),
            ("HOUSE_MAX_TOTAL_OPEN", "300"),
            ("HOUSE_INDEX_ROUNDS", "1"),
            ("HOUSE_INDEX_ID", "7"),
            ("HOUSE_POLL_SECS", "20"),
        ]);
        assert_eq!(
            c,
            Ok(Config {
                keypair_path: "~/h.json".into(),
                rpc_url: "http://127.0.0.1:8899".into(),
                rpc_from_env: true,
                index_rounds: true,
                index_id: 7,
                caps: Caps { per_round: 50 * USDC_ONE, total_open: 300 * USDC_ONE },
                poll_secs: 20,
            })
        );
    }

    #[test]
    fn bad_numbers_fail() {
        let k = ("HOUSE_KEYPAIR", "/k.json");
        assert_eq!(
            parse(&[k, ("HOUSE_MAX_PER_ROUND", "1.5")]),
            Err(ConfigError::NotANumber { var: "HOUSE_MAX_PER_ROUND", value: "1.5".into() })
        );
        assert!(matches!(
            parse(&[k, ("HOUSE_MAX_PER_ROUND", "0")]),
            Err(ConfigError::OutOfRange { var: "HOUSE_MAX_PER_ROUND", value: 0, .. })
        ));
        assert!(matches!(
            parse(&[k, ("HOUSE_MAX_TOTAL_OPEN", "0")]),
            Err(ConfigError::OutOfRange { var: "HOUSE_MAX_TOTAL_OPEN", value: 0, .. })
        ));
        // Overflow of base units (whole USDC x 1e6).
        assert!(matches!(
            parse(&[k, ("HOUSE_MAX_TOTAL_OPEN", "18446744073709551615")]),
            Err(ConfigError::OutOfRange { var: "HOUSE_MAX_TOTAL_OPEN", .. })
        ));
        assert!(matches!(
            parse(&[k, ("HOUSE_POLL_SECS", "9")]),
            Err(ConfigError::OutOfRange { var: "HOUSE_POLL_SECS", value: 9, .. })
        ));
        assert!(matches!(
            parse(&[k, ("HOUSE_POLL_SECS", "21")]),
            Err(ConfigError::OutOfRange { var: "HOUSE_POLL_SECS", value: 21, .. })
        ));
        assert_eq!(
            parse(&[k, ("HOUSE_INDEX_ID", "-1")]),
            Err(ConfigError::NotANumber { var: "HOUSE_INDEX_ID", value: "-1".into() })
        );
    }

    #[test]
    fn index_rounds_flag_is_0_or_1() {
        let k = ("HOUSE_KEYPAIR", "/k.json");
        assert_eq!(parse(&[k, ("HOUSE_INDEX_ROUNDS", "0")]).map(|c| c.index_rounds), Ok(false));
        assert_eq!(parse(&[k, ("HOUSE_INDEX_ROUNDS", " 1 ")]).map(|c| c.index_rounds), Ok(true));
        for bad in ["true", "yes", "", "2"] {
            assert_eq!(
                parse(&[k, ("HOUSE_INDEX_ROUNDS", bad)]),
                Err(ConfigError::NotAFlag { var: "HOUSE_INDEX_ROUNDS", value: bad.into() })
            );
        }
    }

    #[test]
    fn empty_rpc_fails_instead_of_defaulting() {
        assert!(matches!(
            parse(&[("HOUSE_KEYPAIR", "/k.json"), ("SOLANA_DEVNET_RPC", "")]),
            Err(ConfigError::OutOfRange { var: "SOLANA_DEVNET_RPC", .. })
        ));
    }
}
