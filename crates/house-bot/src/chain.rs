//! Chain access for the house bot.
//!
//! - `Chain`: what the poll loop reads and sends. `bot.rs` uses only this trait,
//!   so its tests run on a fake chain with scripted failures.
//! - `RpcChain`: the RPC implementation. Every RPC read goes through
//!   `retry::with_retry` (bounded, logged). Sends are one attempt each: the
//!   caller re-checks chain state between attempts. Keypairs are never printed.

use std::collections::HashMap;

use solana_commitment_config::CommitmentConfig;
use solana_keypair::Keypair;
use solana_rpc_client::rpc_client::RpcClient;
use solana_rpc_client_api::config::{RpcAccountInfoConfig, RpcProgramAccountsConfig, UiAccountEncoding};
use solana_rpc_client_api::filter::{Memcmp, RpcFilterType};

use solana_signer::Signer;

use shadow_client::{
    combo_position_pda, config_pda, decode_combo_position, decode_combo_round, decode_config, decode_index,
    decode_position, decode_round, discriminator, index_pda, position_pda, round_pda, usdc_ata, AccountKind,
    ClientError, Config, IndexAccount, Instruction, Pubkey, RoundStatus, Side, PROGRAM_ID,
};

use crate::decide::{RoundKind, RoundView};
use crate::retry::{with_retry, ATTEMPTS, BASE_DELAY};

/// The Clock sysvar account.
pub const CLOCK_SYSVAR: Pubkey = Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");
/// `Clock` is `#[repr(C)]` {slot u64, epoch_start_timestamp i64, epoch u64,
/// leader_schedule_epoch u64, unix_timestamp i64}, 40 bytes (solana-clock 4.0.0).
pub const CLOCK_LEN: usize = 40;
pub const CLOCK_UNIX_TS_OFFSET: usize = 32;
/// Position and ComboPosition layout: 8-byte discriminator, then `owner: Pubkey`.
pub const POSITION_OWNER_OFFSET: usize = 8;
/// ComboRound layout (Borsh, all fields fixed size): 8-byte discriminator,
/// members [u8; 10], members_len u8, universe_epoch u64, opener Pubkey, then
/// start_ts, end_ts, end_value, back_total, fade_total, matched_total,
/// final_return (8 bytes each), then `status` (1 byte). 8 + 51 + 56 = 115.
pub const COMBO_ROUND_STATUS_OFFSET: usize = 115;
/// Borsh byte of `RoundStatus::Open` (first variant).
pub const STATUS_OPEN_BYTE: u8 = 0;
/// getMultipleAccounts accepts at most 100 keys.
const MULTI_MAX: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum ChainError {
    #[error("rpc {op}: {detail}")]
    Rpc { op: &'static str, detail: String },
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("{0}")]
    Invalid(String),
    /// One transaction send that returned an error (it may still land later).
    #[error("send: {0}")]
    Send(String),
}

pub type Result<T> = core::result::Result<T, ChainError>;

/// One house position, index (`Position`) or combo (`ComboPosition`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HousePosition {
    /// The position account.
    pub key: Pubkey,
    pub kind: RoundKind,
    pub round: Pubkey,
    pub side: Side,
    pub amount: u64,
    pub claimed: bool,
}

/// What a claim needs to know about a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundOutcome {
    pub settled: bool,
    pub refund_only: bool,
    pub final_return: i64,
}

/// Reads and sends of the poll loop. Reads return the state at `confirmed`.
pub trait Chain {
    /// Chain time (Clock sysvar), the clock the program uses for `DepositClosed`.
    fn now(&self) -> Result<i64>;
    /// `Config.paused`.
    fn paused(&self) -> Result<bool>;
    /// Every house position of both kinds, claimed or not.
    fn house_positions(&self) -> Result<Vec<HousePosition>>;
    /// House test-USDC balance in base units.
    fn usdc_balance(&self) -> Result<u64>;
    /// Rounds registered in the watched index's slots (any status).
    fn index_rounds(&self) -> Result<Vec<RoundView>>;
    /// Every combo round with status Open, from any opener.
    fn open_combo_rounds(&self) -> Result<Vec<RoundView>>;
    /// Status of the given rounds. A missing round is an error.
    fn round_outcomes(&self, rounds: &[(Pubkey, RoundKind)]) -> Result<HashMap<Pubkey, RoundOutcome>>;
    /// The house position the round already has on chain, if any (direct PDA reads).
    fn held_side(&self, round: &Pubkey, kind: RoundKind) -> Result<Option<Side>>;
    /// Whether the position account says `claimed`. A missing account is an error.
    fn position_claimed(&self, position: &HousePosition) -> Result<bool>;
    /// One deposit send. Returns the signature.
    fn send_deposit(&self, round: &RoundView, side: Side, amount: u64) -> Result<String>;
    /// One claim send. Returns the signature.
    fn send_claim(&self, position: &HousePosition) -> Result<String>;
}

/// Unix timestamp from Clock sysvar account data.
pub fn parse_clock_unix_ts(data: &[u8]) -> Result<i64> {
    let bytes: [u8; 8] = data
        .get(CLOCK_UNIX_TS_OFFSET..CLOCK_LEN)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| ChainError::Invalid(format!("clock sysvar data is {} bytes, want {CLOCK_LEN}", data.len())))?;
    Ok(i64::from_le_bytes(bytes))
}

fn call<T>(op: &'static str, f: impl FnMut() -> core::result::Result<T, String>) -> Result<T> {
    with_retry(op, ATTEMPTS, BASE_DELAY, std::thread::sleep, f).map_err(|detail| ChainError::Rpc { op, detail })
}

/// Chain time, the same clock the program uses for the deposit deadline.
pub fn chain_now(rpc: &RpcClient) -> Result<i64> {
    let data = call("get clock sysvar", || {
        rpc.get_account_data(&CLOCK_SYSVAR).map_err(|e| e.to_string())
    })?;
    parse_clock_unix_ts(&data)
}

/// Raw account data for each key (`None` when missing), in key order.
pub fn read_accounts(rpc: &RpcClient, keys: &[Pubkey]) -> Result<Vec<Option<Vec<u8>>>> {
    let mut out = Vec::with_capacity(keys.len());
    for chunk in keys.chunks(MULTI_MAX) {
        let accs = call("getMultipleAccounts", || {
            rpc.get_multiple_accounts_with_commitment(chunk, CommitmentConfig::confirmed())
                .map(|r| r.value)
                .map_err(|e| e.to_string())
        })?;
        if accs.len() != chunk.len() {
            return Err(ChainError::Invalid(format!(
                "getMultipleAccounts returned {} accounts for {} keys",
                accs.len(),
                chunk.len()
            )));
        }
        out.extend(accs.into_iter().map(|a| a.map(|a| a.data)));
    }
    Ok(out)
}

fn read_one(rpc: &RpcClient, key: &Pubkey, what: &str) -> Result<Vec<u8>> {
    read_accounts(rpc, &[*key])?
        .pop()
        .flatten()
        .ok_or_else(|| ChainError::Invalid(format!("{what} account {key} not found")))
}

pub fn read_config(rpc: &RpcClient) -> Result<Config> {
    Ok(decode_config(&read_one(rpc, &config_pda().0, "Config")?)?)
}

pub fn read_index(rpc: &RpcClient, index: &Pubkey) -> Result<IndexAccount> {
    Ok(decode_index(&read_one(rpc, index, "Index")?)?)
}

/// All accounts of `kind` owned by `owner` (getProgramAccounts with the
/// discriminator filter and the owner filter at offset 8).
fn owned_accounts(rpc: &RpcClient, kind: AccountKind, owner: &Pubkey) -> Result<Vec<(Pubkey, Vec<u8>)>> {
    program_accounts(
        rpc,
        "getProgramAccounts house positions",
        vec![
            RpcFilterType::Memcmp(Memcmp::new_raw_bytes(0, discriminator(kind).to_vec())),
            RpcFilterType::Memcmp(Memcmp::new_raw_bytes(POSITION_OWNER_OFFSET, owner.to_bytes().to_vec())),
        ],
    )
}

fn program_accounts(rpc: &RpcClient, op: &'static str, filters: Vec<RpcFilterType>) -> Result<Vec<(Pubkey, Vec<u8>)>> {
    let cfg = RpcProgramAccountsConfig {
        filters: Some(filters),
        account_config: RpcAccountInfoConfig {
            encoding: Some(UiAccountEncoding::Base64),
            commitment: Some(CommitmentConfig::confirmed()),
            ..RpcAccountInfoConfig::default()
        },
        ..RpcProgramAccountsConfig::default()
    };
    // Same call as shadow_client::rpc::program_accounts: it returns raw bytes.
    #[allow(deprecated)]
    let accs = call(op, || rpc.get_program_accounts_with_config(&PROGRAM_ID, cfg.clone()).map_err(|e| e.to_string()))?;
    Ok(accs.into_iter().map(|(k, a)| (k, a.data)).collect())
}

/// All house positions of both kinds.
pub fn positions_of(rpc: &RpcClient, owner: &Pubkey) -> Result<Vec<HousePosition>> {
    let mut out = Vec::new();
    for (key, data) in owned_accounts(rpc, AccountKind::Position, owner)? {
        let p = decode_position(&data)?;
        if p.owner != *owner {
            return Err(ChainError::Invalid(format!("position {key} owner {} is not {owner}", p.owner)));
        }
        out.push(HousePosition {
            key,
            kind: RoundKind::Index,
            round: p.round,
            side: p.side,
            amount: p.amount,
            claimed: p.claimed,
        });
    }
    for (key, data) in owned_accounts(rpc, AccountKind::ComboPosition, owner)? {
        let p = decode_combo_position(&data)?;
        if p.owner != *owner {
            return Err(ChainError::Invalid(format!("combo position {key} owner {} is not {owner}", p.owner)));
        }
        out.push(HousePosition {
            key,
            kind: RoundKind::Combo,
            round: p.round,
            side: p.side,
            amount: p.amount,
            claimed: p.claimed,
        });
    }
    Ok(out)
}

/// Every combo round with status Open (status byte filter, then decoded and checked).
pub fn open_combo_rounds(rpc: &RpcClient) -> Result<Vec<RoundView>> {
    let accs = program_accounts(
        rpc,
        "getProgramAccounts open combo rounds",
        vec![
            RpcFilterType::Memcmp(Memcmp::new_raw_bytes(0, discriminator(AccountKind::ComboRound).to_vec())),
            RpcFilterType::Memcmp(Memcmp::new_raw_bytes(COMBO_ROUND_STATUS_OFFSET, vec![STATUS_OPEN_BYTE])),
        ],
    )?;
    let mut out = Vec::with_capacity(accs.len());
    for (key, data) in accs {
        let r = decode_combo_round(&data)?;
        if r.status != RoundStatus::Open {
            return Err(ChainError::Invalid(format!(
                "combo round {key} matched the Open status filter but decodes as {:?}",
                r.status
            )));
        }
        out.push(RoundView {
            key,
            kind: RoundKind::Combo,
            start_ts: r.start_ts,
            open: true,
            back_total: r.back_total,
            fade_total: r.fade_total,
        });
    }
    Ok(out)
}

/// Token balance in base units.
pub fn token_balance(rpc: &RpcClient, token_account: &Pubkey) -> Result<u64> {
    let ui = call("getTokenAccountBalance", || {
        rpc.get_token_account_balance(token_account).map_err(|e| e.to_string())
    })?;
    ui.amount
        .parse::<u64>()
        .map_err(|e| ChainError::Invalid(format!("token balance {:?} of {token_account}: {e}", ui.amount)))
}

pub fn sol_balance(rpc: &RpcClient, key: &Pubkey) -> Result<u64> {
    call("getBalance", || rpc.get_balance(key).map_err(|e| e.to_string()))
}

/// One send attempt (no retry): callers re-check chain state between attempts.
pub fn send_once(rpc: &RpcClient, ixs: &[Instruction], payer: &Keypair) -> Result<String> {
    shadow_client::rpc::send(rpc, ixs, payer, &[]).map_err(|e| ChainError::Send(e.to_string()))
}

/// `Chain` over RPC for one house wallet.
pub struct RpcChain {
    pub rpc: RpcClient,
    house: Keypair,
    pub house_pk: Pubkey,
    pub house_ata: Pubkey,
    /// Index PDA watched when index rounds are on.
    pub index: Option<Pubkey>,
}

impl RpcChain {
    /// `index_id`: `Some` to watch that index's rounds (HOUSE_INDEX_ROUNDS=1).
    pub fn new(rpc: RpcClient, house: Keypair, index_id: Option<u64>) -> Self {
        let house_pk = house.pubkey();
        Self { rpc, house_pk, house_ata: usdc_ata(&house_pk), house, index: index_id.map(|id| index_pda(id).0) }
    }

    fn position_pdas(&self, round: &Pubkey, kind: RoundKind) -> [Pubkey; 2] {
        let pda = |side| match kind {
            RoundKind::Index => position_pda(round, &self.house_pk, side).0,
            RoundKind::Combo => combo_position_pda(round, &self.house_pk, side).0,
        };
        [pda(Side::Back), pda(Side::Fade)]
    }
}

impl Chain for RpcChain {
    fn now(&self) -> Result<i64> {
        chain_now(&self.rpc)
    }

    fn paused(&self) -> Result<bool> {
        Ok(read_config(&self.rpc)?.paused)
    }

    fn house_positions(&self) -> Result<Vec<HousePosition>> {
        positions_of(&self.rpc, &self.house_pk)
    }

    fn usdc_balance(&self) -> Result<u64> {
        token_balance(&self.rpc, &self.house_ata)
    }

    fn index_rounds(&self) -> Result<Vec<RoundView>> {
        let index = self
            .index
            .ok_or_else(|| ChainError::Invalid("index rounds are off (HOUSE_INDEX_ROUNDS is not 1)".into()))?;
        let idx = read_index(&self.rpc, &index)?;
        let keys: Vec<Pubkey> =
            idx.rounds.iter().filter(|s| s.used == 1).map(|s| round_pda(&index, s.start_ts).0).collect();
        let data = read_accounts(&self.rpc, &keys)?;
        let mut out = Vec::with_capacity(keys.len());
        for (key, d) in keys.iter().zip(data) {
            let d = d.ok_or_else(|| ChainError::Invalid(format!("index slot points to missing round {key}")))?;
            let r = decode_round(&d)?;
            if r.index != index {
                return Err(ChainError::Invalid(format!("round {key} belongs to index {}, not {index}", r.index)));
            }
            out.push(RoundView {
                key: *key,
                kind: RoundKind::Index,
                start_ts: r.start_ts,
                open: r.status == RoundStatus::Open,
                back_total: r.back_total,
                fade_total: r.fade_total,
            });
        }
        Ok(out)
    }

    fn open_combo_rounds(&self) -> Result<Vec<RoundView>> {
        open_combo_rounds(&self.rpc)
    }

    fn round_outcomes(&self, rounds: &[(Pubkey, RoundKind)]) -> Result<HashMap<Pubkey, RoundOutcome>> {
        let keys: Vec<Pubkey> = rounds.iter().map(|(k, _)| *k).collect();
        let data = read_accounts(&self.rpc, &keys)?;
        let mut out = HashMap::with_capacity(keys.len());
        for ((key, kind), d) in rounds.iter().zip(data) {
            let d = d.ok_or_else(|| ChainError::Invalid(format!("position points to missing {} round {key}", kind.as_str())))?;
            let o = match kind {
                RoundKind::Index => {
                    let r = decode_round(&d)?;
                    RoundOutcome {
                        settled: r.status == RoundStatus::Settled,
                        refund_only: r.refund_only,
                        final_return: r.final_return,
                    }
                }
                RoundKind::Combo => {
                    let r = decode_combo_round(&d)?;
                    RoundOutcome {
                        settled: r.status == RoundStatus::Settled,
                        refund_only: r.refund_only,
                        final_return: r.final_return,
                    }
                }
            };
            out.insert(*key, o);
        }
        Ok(out)
    }

    fn held_side(&self, round: &Pubkey, kind: RoundKind) -> Result<Option<Side>> {
        let accs = read_accounts(&self.rpc, &self.position_pdas(round, kind))?;
        Ok(if accs[0].is_some() {
            Some(Side::Back)
        } else if accs[1].is_some() {
            Some(Side::Fade)
        } else {
            None
        })
    }

    fn position_claimed(&self, position: &HousePosition) -> Result<bool> {
        let d = read_one(&self.rpc, &position.key, "house position")?;
        Ok(match position.kind {
            RoundKind::Index => decode_position(&d)?.claimed,
            RoundKind::Combo => decode_combo_position(&d)?.claimed,
        })
    }

    fn send_deposit(&self, round: &RoundView, side: Side, amount: u64) -> Result<String> {
        let ix = match round.kind {
            RoundKind::Index => shadow_client::deposit(&self.house_pk, &round.key, &self.house_ata, side, amount),
            RoundKind::Combo => {
                shadow_client::deposit_combo(&self.house_pk, &round.key, &self.house_ata, side, amount)
            }
        };
        send_once(&self.rpc, std::slice::from_ref(&ix), &self.house)
    }

    fn send_claim(&self, p: &HousePosition) -> Result<String> {
        let ix = match p.kind {
            RoundKind::Index => shadow_client::claim(&self.house_pk, &p.round, p.side, &self.house_ata),
            RoundKind::Combo => shadow_client::claim_combo(&self.house_pk, &p.round, p.side, &self.house_ata),
        };
        send_once(&self.rpc, std::slice::from_ref(&ix), &self.house)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shadow_client::Position;

    fn clock_bytes(slot: u64, unix_ts: i64) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&slot.to_le_bytes());
        v.extend_from_slice(&111i64.to_le_bytes()); // epoch_start_timestamp
        v.extend_from_slice(&7u64.to_le_bytes()); // epoch
        v.extend_from_slice(&8u64.to_le_bytes()); // leader_schedule_epoch
        v.extend_from_slice(&unix_ts.to_le_bytes());
        v
    }

    #[test]
    fn clock_layout_matches_the_sdk() {
        use anchor_lang::prelude::Clock;
        assert_eq!(core::mem::size_of::<Clock>(), CLOCK_LEN);
        assert_eq!(core::mem::offset_of!(Clock, unix_timestamp), CLOCK_UNIX_TS_OFFSET);
        use anchor_lang::solana_program::sysvar::SysvarId;
        assert_eq!(CLOCK_SYSVAR, <Clock as SysvarId>::id());
    }

    #[test]
    fn parses_unix_timestamp() {
        assert_eq!(parse_clock_unix_ts(&clock_bytes(5, 1_765_000_000)).map_err(|e| e.to_string()), Ok(1_765_000_000));
    }

    #[test]
    fn short_clock_data_is_an_error() {
        assert!(parse_clock_unix_ts(&clock_bytes(5, 1)[..39]).is_err());
        assert!(parse_clock_unix_ts(&[]).is_err());
    }

    #[test]
    fn position_owner_offset_matches_layout() {
        use anchor_lang::AccountSerialize;
        let owner = Pubkey::new_unique();
        let p = Position {
            owner,
            round: Pubkey::new_unique(),
            side: shadow_client::Side::Fade,
            amount: 5,
            offset: 0,
            claimed: false,
            bump: 1,
        };
        let mut buf = Vec::new();
        p.try_serialize(&mut buf).map_err(|e| e.to_string()).unwrap();
        assert_eq!(&buf[POSITION_OWNER_OFFSET..POSITION_OWNER_OFFSET + 32], owner.as_ref());
        // Size used for the rent figure in README.md.
        assert_eq!(buf.len(), 91);
        assert_eq!(8 + <Position as anchor_lang::Space>::INIT_SPACE, 91);
    }

    #[test]
    fn combo_position_owner_offset_matches_layout() {
        use anchor_lang::AccountSerialize;
        let owner = Pubkey::new_unique();
        let p = shadow_client::ComboPosition {
            owner,
            round: Pubkey::new_unique(),
            side: Side::Back,
            amount: 5,
            offset: 0,
            claimed: false,
            bump: 1,
        };
        let mut buf = Vec::new();
        p.try_serialize(&mut buf).map_err(|e| e.to_string()).unwrap();
        assert_eq!(&buf[POSITION_OWNER_OFFSET..POSITION_OWNER_OFFSET + 32], owner.as_ref());
        assert_eq!(buf.len(), 91);
    }

    fn combo_round_bytes(status: RoundStatus) -> Vec<u8> {
        use anchor_lang::AccountSerialize;
        let r = shadow_client::ComboRound {
            members: [7; 10],
            members_len: 5,
            universe_epoch: u64::MAX,
            opener: Pubkey::new_from_array([0xAB; 32]),
            start_ts: -1,
            end_ts: -1,
            end_value: u64::MAX,
            back_total: u64::MAX,
            fade_total: u64::MAX,
            matched_total: u64::MAX,
            final_return: -1,
            status,
            refund_only: true,
            paid_out: u64::MAX,
            positions: u32::MAX,
            bump: 0xEE,
        };
        let mut buf = Vec::new();
        r.try_serialize(&mut buf).map_err(|e| e.to_string()).unwrap();
        buf
    }

    #[test]
    fn combo_round_status_offset_matches_layout() {
        // Every other field holds a non-0/1/2 pattern, so only the status byte can match.
        assert_eq!(combo_round_bytes(RoundStatus::Open)[COMBO_ROUND_STATUS_OFFSET], STATUS_OPEN_BYTE);
        assert_eq!(combo_round_bytes(RoundStatus::Live)[COMBO_ROUND_STATUS_OFFSET], 1);
        assert_eq!(combo_round_bytes(RoundStatus::Settled)[COMBO_ROUND_STATUS_OFFSET], 2);
        let open = combo_round_bytes(RoundStatus::Open);
        let live = combo_round_bytes(RoundStatus::Live);
        let diff: Vec<usize> = (0..open.len()).filter(|&i| open[i] != live[i]).collect();
        assert_eq!(diff, vec![COMBO_ROUND_STATUS_OFFSET]);
        // The bot's decoder reads the same bytes back.
        let r = shadow_client::decode_combo_round(&open).map_err(|e| e.to_string()).unwrap();
        assert_eq!(r.status, RoundStatus::Open);
    }
}
