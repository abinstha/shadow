//! Command line and environment.

use std::path::PathBuf;

use crate::combo::ComboTiming;
use crate::engine::RoundTiming;
use crate::error::KeeperError;

pub const ENV_MAINNET_RPC: &str = "SOLANA_MAINNET_RPC";
pub const ENV_DEVNET_RPC: &str = "SOLANA_DEVNET_RPC";
pub const ENV_KEYPAIR: &str = "KEEPER_KEYPAIR";
/// Admin keypair path: needed only when the demo index must be created.
pub const ENV_ADMIN_KEYPAIR: &str = "KEEPER_ADMIN_KEYPAIR";
pub const ENV_ROUND_SECS: &str = "ROUND_SECS";
pub const ENV_ROUND_EVERY_SECS: &str = "ROUND_EVERY_SECS";
pub const ENV_DB: &str = "SHADOW_DB";
/// `1`: also run the Index-1 flow in `--submit` (default off).
pub const ENV_LEGACY_INDEX: &str = "KEEPER_LEGACY_INDEX";
/// Read by `price_feed::from_env` (`coingecko` default).
pub const ENV_PRICE_SOURCE: &str = "PRICE_SOURCE";

pub const DEFAULT_DB: &str = "./shadow.sqlite";

pub const USAGE: &str = "\
usage: keeper [--dry-run | --submit] [--max-steps N]

  --dry-run      (default) no chain writes; rounds are simulated in SQLite
  --submit       devnet: post_feed every 60 s, open preset combo rounds, start/settle/
                 expire every combo round, mirror the chain into SHADOW_DB
  --max-steps N  stop after N step attempts (exit 1 if any failed)

env:
  PRICE_SOURCE          coingecko (default) | pyth-onchain | pyth-hermes
  SOLANA_MAINNET_RPC    Phoenix accounts; also Pyth accounts unless PYTH_RPC_URL is set
                        (default https://api.mainnet-beta.solana.com)
  SHADOW_DB             SQLite file the API reads (default ./shadow.sqlite)
  ROUND_SECS            round length, a multiple of 60 (default 600);
                        --submit combos: [300, 1200]; index rounds: [300, 86400]
  ROUND_EVERY_SECS      a round starts every N s, a multiple of 60 (default 600);
                        --submit combos: at most 1800
  SOLANA_DEVNET_RPC     --submit: devnet RPC (default https://api.devnet.solana.com)
  KEEPER_KEYPAIR        --submit: keeper keypair path (required)
  KEEPER_ADMIN_KEYPAIR  --submit: admin keypair path, only to create a missing index
  KEEPER_LEGACY_INDEX   --submit: 1 = also run the Index-1 flow (default 0, off)
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    DryRun,
    Submit,
}

impl Mode {
    /// The `source` column value for rows this mode writes.
    pub fn db_source(self) -> &'static str {
        match self {
            Mode::DryRun => "keeper-dry-run",
            Mode::Submit => "keeper",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub mode: Mode,
    pub db_path: PathBuf,
    pub mainnet_rpc: String,
    pub max_steps: Option<u64>,
    pub timing: RoundTiming,
    /// `--submit`: set (default public devnet).
    pub devnet_rpc: Option<String>,
    pub keypair: Option<PathBuf>,
    pub admin_keypair: Option<PathBuf>,
    /// `--submit`: combo round timing (always set in submit mode).
    pub combo_timing: Option<ComboTiming>,
    /// `--submit`: also run the Index-1 flow (`KEEPER_LEGACY_INDEX=1`).
    pub legacy_index: bool,
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run(Config),
    Help,
}

/// `None` when unset; an error when set but blank (a config mistake, not a default).
fn non_empty(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &str,
) -> Result<Option<String>, KeeperError> {
    match lookup(key) {
        None => Ok(None),
        Some(v) if v.trim().is_empty() => {
            Err(KeeperError::Config(format!("{key} is set but empty")))
        }
        Some(v) => Ok(Some(v.trim().to_string())),
    }
}

/// Parse arguments (without the program name) and environment values.
pub fn parse(
    args: &[String],
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<Command, KeeperError> {
    let mut mode: Option<Mode> = None;
    let mut max_steps = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" | "--submit" => {
                let m = if a == "--dry-run" {
                    Mode::DryRun
                } else {
                    Mode::Submit
                };
                if mode.is_some_and(|old| old != m) {
                    return Err(KeeperError::Config(
                        "--dry-run and --submit exclude each other".into(),
                    ));
                }
                mode = Some(m);
            }
            "--max-steps" => {
                let v = it
                    .next()
                    .ok_or_else(|| KeeperError::Config("--max-steps needs a number".into()))?;
                let n: u64 = v
                    .parse()
                    .map_err(|e| KeeperError::Config(format!("--max-steps {v:?}: {e}")))?;
                if n == 0 {
                    return Err(KeeperError::Config("--max-steps must be at least 1".into()));
                }
                max_steps = Some(n);
            }
            "-h" | "--help" => return Ok(Command::Help),
            other => {
                return Err(KeeperError::Config(format!(
                    "unknown argument {other:?}\n{USAGE}"
                )))
            }
        }
    }
    let mode = mode.unwrap_or(Mode::DryRun);
    let db_path =
        PathBuf::from(non_empty(&lookup, ENV_DB)?.unwrap_or_else(|| DEFAULT_DB.to_string()));
    let mainnet_rpc = non_empty(&lookup, ENV_MAINNET_RPC)?
        .unwrap_or_else(|| phoenix_reader::DEFAULT_RPC_URL.to_string());
    let mut devnet_rpc = non_empty(&lookup, ENV_DEVNET_RPC)?;
    let keypair = non_empty(&lookup, ENV_KEYPAIR)?.map(PathBuf::from);
    let admin_keypair = non_empty(&lookup, ENV_ADMIN_KEYPAIR)?.map(PathBuf::from);
    if mode == Mode::Submit {
        if keypair.is_none() {
            return Err(KeeperError::Config(format!("--submit needs {ENV_KEYPAIR}")));
        }
        if devnet_rpc.is_none() {
            devnet_rpc = Some(shadow_client::rpc::DEVNET_URL.to_string());
        }
    }
    let round_secs =
        parse_num::<u32>(&lookup, ENV_ROUND_SECS)?.unwrap_or(RoundTiming::DEMO.round_secs);
    let every_secs =
        parse_num::<i64>(&lookup, ENV_ROUND_EVERY_SECS)?.unwrap_or(RoundTiming::DEMO.every_secs);
    let timing = RoundTiming::new(round_secs, every_secs)?;
    let legacy_index = match non_empty(&lookup, ENV_LEGACY_INDEX)?.as_deref() {
        None | Some("0") => false,
        Some("1") => true,
        Some(other) => {
            return Err(KeeperError::Config(format!(
                "{ENV_LEGACY_INDEX} {other:?}: expected 0 or 1"
            )))
        }
    };
    let combo_timing = if mode == Mode::Submit {
        Some(ComboTiming::new(round_secs, every_secs)?)
    } else {
        None
    };
    Ok(Command::Run(Config {
        mode,
        db_path,
        mainnet_rpc,
        max_steps,
        timing,
        devnet_rpc,
        keypair,
        admin_keypair,
        combo_timing,
        legacy_index,
    }))
}

/// A numeric env value; `None` when unset, an error when set but not a number.
fn parse_num<N: std::str::FromStr>(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &str,
) -> Result<Option<N>, KeeperError>
where
    N::Err: std::fmt::Display,
{
    non_empty(lookup, key)?
        .map(|v| {
            v.parse::<N>()
                .map_err(|e| KeeperError::Config(format!("{key} {v:?}: {e}")))
        })
        .transpose()
}

/// Lookup for `price_feed::from_lookup`: `PYTH_RPC_URL` falls back to
/// `SOLANA_MAINNET_RPC`, so one mainnet RPC setting serves both reads.
/// Every other key reads the environment unchanged.
pub fn price_lookup(lookup: impl Fn(&str) -> Option<String>) -> impl Fn(&str) -> Option<String> {
    move |key| {
        if key == price_feed::env_keys::PYTH_RPC_URL {
            lookup(key).or_else(|| lookup(ENV_MAINNET_RPC))
        } else {
            lookup(key)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn default_is_dry_run_with_defaults() {
        let Command::Run(c) = parse(&[], env(&[])).unwrap() else {
            panic!("help")
        };
        assert_eq!(c.mode, Mode::DryRun);
        assert_eq!(c.db_path, PathBuf::from(DEFAULT_DB));
        assert_eq!(c.mainnet_rpc, phoenix_reader::DEFAULT_RPC_URL);
        assert_eq!(c.max_steps, None);
    }

    #[test]
    fn env_and_flags() {
        let e = env(&[(ENV_DB, "/x/db.sqlite"), (ENV_MAINNET_RPC, "http://rpc")]);
        let Command::Run(c) = parse(&args(&["--dry-run", "--max-steps", "3"]), e).unwrap() else {
            panic!("help")
        };
        assert_eq!(c.db_path, PathBuf::from("/x/db.sqlite"));
        assert_eq!(c.mainnet_rpc, "http://rpc");
        assert_eq!(c.max_steps, Some(3));
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(parse(&args(&["--dry-run", "--submit"]), env(&[])).is_err());
        assert!(parse(&args(&["--max-steps"]), env(&[])).is_err());
        assert!(parse(&args(&["--max-steps", "0"]), env(&[])).is_err());
        assert!(parse(&args(&["--bogus"]), env(&[])).is_err());
        let err = parse(&[], env(&[(ENV_DB, "  ")])).unwrap_err();
        assert!(
            err.to_string().contains("SHADOW_DB is set but empty"),
            "{err}"
        );
    }

    #[test]
    fn submit_needs_the_keeper_keypair_and_defaults_to_devnet() {
        let err = parse(&args(&["--submit"]), env(&[])).unwrap_err();
        assert!(err.to_string().contains(ENV_KEYPAIR), "{err}");
        let e = env(&[(ENV_KEYPAIR, "/k.json"), (ENV_ADMIN_KEYPAIR, "/a.json")]);
        let Command::Run(c) = parse(&args(&["--submit"]), e).unwrap() else {
            panic!("help")
        };
        assert_eq!(c.mode, Mode::Submit);
        assert_eq!(
            c.devnet_rpc.as_deref(),
            Some("https://api.devnet.solana.com")
        );
        assert_eq!(c.keypair, Some(PathBuf::from("/k.json")));
        assert_eq!(c.admin_keypair, Some(PathBuf::from("/a.json")));
        assert_eq!(c.timing, RoundTiming::DEMO);
        assert_eq!(c.combo_timing, Some(ComboTiming::DEFAULT));
        assert!(!c.legacy_index);
    }

    #[test]
    fn legacy_index_flag_and_combo_timing_in_submit_mode() {
        let base = [(ENV_KEYPAIR, "/k.json")];
        let with = |extra: &[(&'static str, &'static str)]| {
            let mut v = base.to_vec();
            v.extend_from_slice(extra);
            parse(&args(&["--submit"]), env(&v))
        };
        let Command::Run(c) = with(&[(ENV_LEGACY_INDEX, "1")]).unwrap() else {
            panic!("help")
        };
        assert!(c.legacy_index);
        let Command::Run(c) = with(&[(ENV_LEGACY_INDEX, "0")]).unwrap() else {
            panic!("help")
        };
        assert!(!c.legacy_index);
        let err = with(&[(ENV_LEGACY_INDEX, "yes")]).unwrap_err();
        assert!(err.to_string().contains("KEEPER_LEGACY_INDEX"), "{err}");
        // 30-minute rounds fit the index flow but not combos (max 1200 s).
        let err = with(&[(ENV_ROUND_SECS, "1800"), (ENV_ROUND_EVERY_SECS, "1800")]).unwrap_err();
        assert!(err.to_string().contains("combo rounds"), "{err}");
        let Command::Run(c) =
            with(&[(ENV_ROUND_SECS, "300"), (ENV_ROUND_EVERY_SECS, "300")]).unwrap()
        else {
            panic!("help")
        };
        assert_eq!(
            c.combo_timing,
            Some(ComboTiming {
                round_secs: 300,
                every_secs: 300
            })
        );
        // Dry-run keeps the index-only limits.
        let Command::Run(c) = parse(
            &[],
            env(&[(ENV_ROUND_SECS, "1800"), (ENV_ROUND_EVERY_SECS, "1800")]),
        )
        .unwrap() else {
            panic!("help")
        };
        assert_eq!(c.combo_timing, None);
    }

    #[test]
    fn round_timing_from_env_is_checked() {
        let ok = env(&[(ENV_ROUND_SECS, "300"), (ENV_ROUND_EVERY_SECS, "300")]);
        let Command::Run(c) = parse(&[], ok).unwrap() else {
            panic!("help")
        };
        assert_eq!((c.timing.round_secs, c.timing.every_secs), (300, 300));
        for (secs, every, want) in [
            ("240", "300", "ROUND_SECS 240"),
            ("330", "300", "ROUND_SECS 330"),
            ("86460", "300", "ROUND_SECS 86460"),
            ("300", "90", "ROUND_EVERY_SECS 90"),
            ("300", "0", "ROUND_EVERY_SECS 0"),
            ("x", "300", "ROUND_SECS \"x\""),
            // 24 h rounds every 30 min need 51 slots; the program has 32.
            ("86400", "1800", "needs 51 round slots"),
        ] {
            let e = env(&[(ENV_ROUND_SECS, secs), (ENV_ROUND_EVERY_SECS, every)]);
            let err = parse(&[], e).unwrap_err();
            assert!(err.to_string().contains(want), "{secs}/{every}: {err}");
        }
        // Hourly 24 h rounds (the old dry-run) still fit.
        assert!(RoundTiming::new(86_400, 3_600).is_ok());
    }

    #[test]
    fn pyth_rpc_uses_mainnet_rpc_unless_set() {
        let l = price_lookup(env(&[(ENV_MAINNET_RPC, "http://main")]));
        assert_eq!(l("PYTH_RPC_URL").as_deref(), Some("http://main"));
        let l = price_lookup(env(&[
            (ENV_MAINNET_RPC, "http://main"),
            ("PYTH_RPC_URL", "http://pyth"),
        ]));
        assert_eq!(l("PYTH_RPC_URL").as_deref(), Some("http://pyth"));
        assert_eq!(l("PRICE_SOURCE"), None);
    }
}
