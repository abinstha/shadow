//! Raw account bytes for one consistent Phoenix snapshot: fetch, save, load.
//!
//! Address discovery follows the SDK (`phoenix-rise-core` 0.14.0,
//! `PhoenixAccountClient::fetch_trader_snapshot_for_program`):
//! - GlobalConfig = PDA `["global"]` of the Phoenix program.
//! - GTI arena `i` = PDA `["global_trader_index", i as u16 LE]`
//!   (`phoenix_rise_accounts::pda::derive_global_trader_index_address`).
//! - ATB arena `i` = PDA `["active_trader_buffer", i as u16 LE]`
//!   (`derive_active_trader_buffer_address`).
//! - Arena counts come from each header's superblock `num_arenas`.
//! - PerpAssetMap address comes from `GlobalConfig::perp_asset_map_key`.
//!
//! The data accounts are fetched in ONE `getMultipleAccounts` call, so they
//! share one slot. Arena counts are re-checked against the discovery call.

use std::path::Path;

use phoenix_rise::accounts::global_config::GlobalConfig;
use phoenix_rise::accounts::multi_arena::MultiArenaHeader;
use phoenix_rise::accounts::pda::{
    derive_active_trader_buffer_address, derive_global_trader_index_address,
};
use phoenix_rise::accounts::PhoenixAccount;
use solana_pubkey::Pubkey;

use crate::rpc::{AccountBatch, RpcAccount, RpcClient, MAX_ACCOUNTS_PER_CALL};
use crate::ReaderError;

/// Phoenix perps program, mainnet. Copied from `phoenix-rise-ix` 0.14.0
/// `constants::PROD_PHOENIX_PROGRAM_ID` (that crate is not a dependency here).
pub const PHOENIX_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih");

/// Phoenix GlobalConfiguration, mainnet. Copied from `phoenix-rise-ix` 0.14.0
/// `constants::PROD_PHOENIX_GLOBAL_CONFIGURATION`. Checked against the PDA.
pub const PHOENIX_GLOBAL_CONFIGURATION: Pubkey =
    solana_pubkey::pubkey!("2zskx2iyCvb6Stg7RBZkt1f6MrF4dpYtMG3yMvKwqtUZ");

/// GlobalConfig PDA, as the SDK derives it.
pub fn global_config_address(program: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"global"], program).0
}

/// Raw bytes of every account one snapshot needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSnapshot {
    pub context_slot: u64,
    pub program_id: Pubkey,
    pub global_config_address: Pubkey,
    pub global_config: Vec<u8>,
    pub perp_asset_map_address: Pubkey,
    pub perp_asset_map: Vec<u8>,
    /// GTI header (index 0) then overflow arenas, in arena order.
    pub gti: Vec<(Pubkey, Vec<u8>)>,
    /// ATB header (index 0) then overflow arenas, in arena order.
    pub atb: Vec<(Pubkey, Vec<u8>)>,
}

impl RawSnapshot {
    /// (name, address, byte length) of every account, for reporting.
    pub fn account_sizes(&self) -> Vec<(String, Pubkey, usize)> {
        let mut out = vec![
            (
                "GlobalConfig".to_string(),
                self.global_config_address,
                self.global_config.len(),
            ),
            (
                "PerpAssetMap".to_string(),
                self.perp_asset_map_address,
                self.perp_asset_map.len(),
            ),
        ];
        for (i, (key, data)) in self.gti.iter().enumerate() {
            out.push((format!("GlobalTraderIndex[{i}]"), *key, data.len()));
        }
        for (i, (key, data)) in self.atb.iter().enumerate() {
            out.push((format!("ActiveTraderBuffer[{i}]"), *key, data.len()));
        }
        out
    }
}

fn arena_count(data: &[u8], kind: PhoenixAccount) -> Result<u16, ReaderError> {
    let header =
        MultiArenaHeader::try_from_account_bytes(kind.account_name(), data, kind.discriminant())
            .map_err(|source| ReaderError::Decode {
                account: kind.account_name().to_string(),
                source,
            })?;
    match header.num_arenas() {
        0 => Err(ReaderError::Identity {
            reason: format!("{} has zero arenas (uninitialized)", kind.account_name()),
        }),
        n => Ok(n),
    }
}

fn take(
    batch: &AccountBatch,
    index: usize,
    address: &Pubkey,
    program: &Pubkey,
) -> Result<Vec<u8>, ReaderError> {
    let account: &RpcAccount = batch
        .accounts
        .get(index)
        .and_then(Option::as_ref)
        .ok_or(ReaderError::MissingAccount { address: *address })?;
    if account.owner != *program {
        return Err(ReaderError::WrongOwner {
            address: *address,
            owner: account.owner,
            expected: *program,
        });
    }
    Ok(account.data.clone())
}

fn config_refs(config: &[u8]) -> Result<GlobalConfig, ReaderError> {
    GlobalConfig::try_from_account_bytes(config).map_err(|source| ReaderError::Decode {
        account: "GlobalConfig".to_string(),
        source,
    })
}

/// Fetch one consistent raw snapshot of GlobalConfig, PerpAssetMap, GTI and ATB.
pub fn fetch_raw(rpc: &RpcClient, program: &Pubkey) -> Result<RawSnapshot, ReaderError> {
    let config_key = global_config_address(program);
    if *program == PHOENIX_PROGRAM_ID && config_key != PHOENIX_GLOBAL_CONFIGURATION {
        return Err(ReaderError::Identity {
            reason: format!(
                "GlobalConfig PDA {config_key} differs from SDK constant {PHOENIX_GLOBAL_CONFIGURATION}"
            ),
        });
    }
    let gti0 = derive_global_trader_index_address(program, 0);
    let atb0 = derive_active_trader_buffer_address(program, 0);

    // Discovery: arena counts and the PerpAssetMap address.
    let discovery = rpc.get_multiple_accounts(&[config_key, gti0, atb0], None)?;
    let config_bytes = take(&discovery, 0, &config_key, program)?;
    let config = config_refs(&config_bytes)?;
    check_config_refs(&config, &config_key, &gti0, &atb0)?;
    let pam_key = Pubkey::new_from_array(config.perp_asset_map_key());
    let gti_count = arena_count(
        &take(&discovery, 1, &gti0, program)?,
        PhoenixAccount::GlobalTraderIndexHeader,
    )?;
    let atb_count = arena_count(
        &take(&discovery, 2, &atb0, program)?,
        PhoenixAccount::ActiveTraderBufferHeader,
    )?;

    // Data: every account in one call, so they share one slot.
    let gti_keys: Vec<Pubkey> = (0..gti_count)
        .map(|i| derive_global_trader_index_address(program, i))
        .collect();
    let atb_keys: Vec<Pubkey> = (0..atb_count)
        .map(|i| derive_active_trader_buffer_address(program, i))
        .collect();
    let keys: Vec<Pubkey> = [config_key, pam_key]
        .into_iter()
        .chain(gti_keys.iter().copied())
        .chain(atb_keys.iter().copied())
        .collect();
    if keys.len() > MAX_ACCOUNTS_PER_CALL {
        return Err(ReaderError::TooManyAccounts {
            count: keys.len(),
            maximum: MAX_ACCOUNTS_PER_CALL,
        });
    }
    let batch = rpc.get_multiple_accounts(&keys, Some(discovery.context_slot))?;
    if batch.context_slot < discovery.context_slot {
        return Err(ReaderError::Identity {
            reason: format!(
                "data slot {} precedes discovery slot {}",
                batch.context_slot, discovery.context_slot
            ),
        });
    }
    let global_config = take(&batch, 0, &config_key, program)?;
    let config = config_refs(&global_config)?;
    check_config_refs(&config, &config_key, &gti0, &atb0)?;
    if config.perp_asset_map_key() != pam_key.to_bytes() {
        return Err(ReaderError::Identity {
            reason: "PerpAssetMap key changed between discovery and data calls".to_string(),
        });
    }
    let perp_asset_map = take(&batch, 1, &pam_key, program)?;
    let mut gti = Vec::with_capacity(gti_keys.len());
    for (i, key) in gti_keys.iter().enumerate() {
        gti.push((*key, take(&batch, 2 + i, key, program)?));
    }
    let mut atb = Vec::with_capacity(atb_keys.len());
    for (i, key) in atb_keys.iter().enumerate() {
        atb.push((*key, take(&batch, 2 + gti_keys.len() + i, key, program)?));
    }
    for (kind, data, discovered) in [
        (
            PhoenixAccount::GlobalTraderIndexHeader,
            &gti[0].1,
            gti_count,
        ),
        (
            PhoenixAccount::ActiveTraderBufferHeader,
            &atb[0].1,
            atb_count,
        ),
    ] {
        let actual = arena_count(data, kind)?;
        if actual != discovered {
            return Err(ReaderError::ArenaCountChanged {
                account: kind.account_name(),
                discovered,
                actual,
            });
        }
    }
    Ok(RawSnapshot {
        context_slot: batch.context_slot,
        program_id: *program,
        global_config_address: config_key,
        global_config,
        perp_asset_map_address: pam_key,
        perp_asset_map,
        gti,
        atb,
    })
}

fn check_config_refs(
    config: &GlobalConfig,
    config_key: &Pubkey,
    gti0: &Pubkey,
    atb0: &Pubkey,
) -> Result<(), ReaderError> {
    if config.account_key() != config_key.to_bytes()
        || config.global_trader_index_header_key() != gti0.to_bytes()
        || config.active_trader_buffer_header_key() != atb0.to_bytes()
    {
        return Err(ReaderError::Identity {
            reason: "GlobalConfig does not reference the derived GTI/ATB PDAs".to_string(),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Fixtures: one file per account plus a `manifest.txt`.
// Manifest lines: `slot <u64>`, `program <b58>`, then
// `<kind> <b58 address> <file name>` with kind in config|pam|gti|atb.
// ---------------------------------------------------------------------------

fn io_err(path: &Path, source: std::io::Error) -> ReaderError {
    ReaderError::Fixture {
        path: path.display().to_string(),
        reason: source.to_string(),
    }
}

/// Write the raw snapshot into `dir` (created if missing).
pub fn save_fixture(raw: &RawSnapshot, dir: &Path) -> Result<(), ReaderError> {
    std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
    let mut manifest = format!("slot {}\nprogram {}\n", raw.context_slot, raw.program_id);
    let mut write = |kind: &str, key: &Pubkey, name: String, data: &[u8]| {
        let path = dir.join(&name);
        std::fs::write(&path, data).map_err(|e| io_err(&path, e))?;
        manifest.push_str(&format!("{kind} {key} {name}\n"));
        Ok::<(), ReaderError>(())
    };
    write(
        "config",
        &raw.global_config_address,
        "global_config.bin".to_string(),
        &raw.global_config,
    )?;
    write(
        "pam",
        &raw.perp_asset_map_address,
        "perp_asset_map.bin".to_string(),
        &raw.perp_asset_map,
    )?;
    for (i, (key, data)) in raw.gti.iter().enumerate() {
        write("gti", key, format!("gti_{i}.bin"), data)?;
    }
    for (i, (key, data)) in raw.atb.iter().enumerate() {
        write("atb", key, format!("atb_{i}.bin"), data)?;
    }
    let path = dir.join("manifest.txt");
    std::fs::write(&path, manifest).map_err(|e| io_err(&path, e))
}

/// Load a raw snapshot written by [`save_fixture`].
pub fn load_fixture(dir: &Path) -> Result<RawSnapshot, ReaderError> {
    let manifest_path = dir.join("manifest.txt");
    let manifest =
        std::fs::read_to_string(&manifest_path).map_err(|e| io_err(&manifest_path, e))?;
    let fixture_err = |reason: String| ReaderError::Fixture {
        path: manifest_path.display().to_string(),
        reason,
    };
    let parse_key = |s: &str| {
        s.parse::<Pubkey>()
            .map_err(|e| fixture_err(format!("bad pubkey {s:?}: {e}")))
    };
    let mut slot = None;
    let mut program = None;
    let mut config = None;
    let mut pam = None;
    let mut gti = Vec::new();
    let mut atb = Vec::new();
    for line in manifest.lines().filter(|l| !l.trim().is_empty()) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts.as_slice() {
            ["slot", v] => {
                slot = Some(
                    v.parse::<u64>()
                        .map_err(|e| fixture_err(format!("bad slot {v:?}: {e}")))?,
                )
            }
            ["program", v] => program = Some(parse_key(v)?),
            [kind, key, file] => {
                let key = parse_key(key)?;
                let path = dir.join(file);
                let data = std::fs::read(&path).map_err(|e| io_err(&path, e))?;
                match *kind {
                    "config" => config = Some((key, data)),
                    "pam" => pam = Some((key, data)),
                    "gti" => gti.push((key, data)),
                    "atb" => atb.push((key, data)),
                    other => return Err(fixture_err(format!("unknown kind {other:?}"))),
                }
            }
            _ => return Err(fixture_err(format!("bad line {line:?}"))),
        }
    }
    let (global_config_address, global_config) =
        config.ok_or_else(|| fixture_err("missing config".to_string()))?;
    let (perp_asset_map_address, perp_asset_map) =
        pam.ok_or_else(|| fixture_err("missing pam".to_string()))?;
    if gti.is_empty() || atb.is_empty() {
        return Err(fixture_err("missing gti or atb".to_string()));
    }
    Ok(RawSnapshot {
        context_slot: slot.ok_or_else(|| fixture_err("missing slot".to_string()))?,
        program_id: program.ok_or_else(|| fixture_err("missing program".to_string()))?,
        global_config_address,
        global_config,
        perp_asset_map_address,
        perp_asset_map,
        gti,
        atb,
    })
}
