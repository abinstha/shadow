//! Shadow program client: PDA helpers, one instruction builder per program
//! instruction, and account decoders (Config, Index, Round, Position, and the
//! Round 3 combo accounts Feed, ComboRound, ComboPosition).
//!
//! Built on the program crate itself (`shadow` with `no-entrypoint`): instruction
//! data and account metas come from the Anchor-generated `shadow::instruction::*`
//! and `shadow::accounts::*` types, so discriminators and argument order match the
//! deployed program by construction. `tests/idl.rs` checks every builder against
//! `target/idl/shadow.json`.

use anchor_lang::{AccountDeserialize, Discriminator, InstructionData, ToAccountMetas};
use anchor_spl::associated_token;

pub use anchor_lang::prelude::Pubkey;
pub use anchor_lang::solana_program::instruction::Instruction;
pub use shadow::constants::{
    COMBO_MAX_LEAD_SECS, COMBO_MAX_MEMBERS, COMBO_MAX_SECS, COMBO_MIN_MEMBERS, COMBO_MIN_SECS,
    COMBO_POSITION_SEED, COMBO_SEED, CONFIG_SEED, FAUCET_MAX, FEED_SEED, FEED_STEPS, INDEX_SEED,
    MAX_MEMBERS, MAX_ROUND_SECS, MIN_ROUND_SECS, MINT_SEED, POSITION_SEED, ROUND_SEED,
    UNIVERSE_MAX, UNIVERSE_MIN, USDC_DECIMALS, USDC_ONE, VAULT_SEED,
};
pub use shadow::state::{
    ComboPosition, ComboRound, Config, Feed, FeedEntry, IndexAccount, Position, Round,
    RoundStatus, Side,
};
pub use shadow::ID as PROGRAM_ID;

pub mod rpc;
pub mod universe;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("account data is {len} bytes, shorter than {need} bytes for {kind}")]
    TooShort { kind: &'static str, len: usize, need: usize },
    #[error("account discriminator does not match {kind}")]
    WrongDiscriminator { kind: &'static str },
    #[error("cannot decode {kind}: {detail}")]
    Decode { kind: &'static str, detail: String },
    #[error("{0}")]
    Input(String),
    #[error("rpc: {0}")]
    Rpc(String),
    #[error("keypair {path}: {detail}")]
    Keypair { path: String, detail: String },
    #[error("phoenix: {0}")]
    Phoenix(String),
    #[error("price source: {0}")]
    Price(String),
}

pub type Result<T> = core::result::Result<T, ClientError>;

// ---------------------------------------------------------------- PDAs

pub fn config_pda() -> (Pubkey, u8) {
    Pubkey::find_program_address(&[CONFIG_SEED], &PROGRAM_ID)
}

pub fn mint_pda() -> (Pubkey, u8) {
    Pubkey::find_program_address(&[MINT_SEED], &PROGRAM_ID)
}

pub fn vault_pda() -> (Pubkey, u8) {
    Pubkey::find_program_address(&[VAULT_SEED], &PROGRAM_ID)
}

pub fn index_pda(id: u64) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[INDEX_SEED, &id.to_le_bytes()], &PROGRAM_ID)
}

pub fn round_pda(index: &Pubkey, start_ts: i64) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[ROUND_SEED, index.as_ref(), &start_ts.to_le_bytes()], &PROGRAM_ID)
}

pub fn position_pda(round: &Pubkey, owner: &Pubkey, side: Side) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[POSITION_SEED, round.as_ref(), owner.as_ref(), &[side.seed()]],
        &PROGRAM_ID,
    )
}

/// The shared combo feed: `["feed"]`.
pub fn feed_pda() -> (Pubkey, u8) {
    Pubkey::find_program_address(&[FEED_SEED], &PROGRAM_ID)
}

/// A combo round: `["combo", members (sorted universe slots), start_ts LE]`.
pub fn combo_round_pda(members: &[u8], start_ts: i64) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[COMBO_SEED, members, &start_ts.to_le_bytes()], &PROGRAM_ID)
}

/// A combo position: `["combo_position", round, owner, [side]]`.
pub fn combo_position_pda(round: &Pubkey, owner: &Pubkey, side: Side) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[COMBO_POSITION_SEED, round.as_ref(), owner.as_ref(), &[side.seed()]],
        &PROGRAM_ID,
    )
}

/// The wallet's associated token account for test USDC.
pub fn usdc_ata(owner: &Pubkey) -> Pubkey {
    associated_token::get_associated_token_address(owner, &mint_pda().0)
}

// ---------------------------------------------------------------- instructions

fn ix(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: PROGRAM_ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

const TOKEN: Pubkey = anchor_spl::token::ID;
const SYSTEM: Pubkey = anchor_lang::system_program::ID;

/// `init_config(keeper)`: the signer `admin` pays and becomes admin.
pub fn init_config(admin: &Pubkey, keeper: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::InitConfig {
            admin: *admin,
            config: config_pda().0,
            usdc_mint: mint_pda().0,
            vault: vault_pda().0,
            token_program: TOKEN,
            system_program: SYSTEM,
        },
        shadow::instruction::InitConfig { keeper: *keeper },
    )
}

/// `faucet(amount)`: mints `amount` base units (1..=FAUCET_MAX) to `to`, a token
/// account of the test mint. `user` signs (any wallet).
pub fn faucet(user: &Pubkey, to: &Pubkey, amount: u64) -> Instruction {
    ix(
        shadow::accounts::Faucet {
            user: *user,
            config: config_pda().0,
            usdc_mint: mint_pda().0,
            to: *to,
            token_program: TOKEN,
        },
        shadow::instruction::Faucet { amount },
    )
}

/// Creates `owner`'s test-USDC ATA if missing (SPL associated-token idempotent).
pub fn create_usdc_ata_idempotent(payer: &Pubkey, owner: &Pubkey) -> Instruction {
    associated_token::spl_associated_token_account::instruction::create_associated_token_account_idempotent(
        payer,
        owner,
        &mint_pda().0,
        &TOKEN,
    )
}

/// `create_index(id, members)`: admin only.
pub fn create_index(admin: &Pubkey, id: u64, members: Vec<Pubkey>) -> Instruction {
    ix(
        shadow::accounts::CreateIndex {
            admin: *admin,
            config: config_pda().0,
            index: index_pda(id).0,
            system_program: SYSTEM,
        },
        shadow::instruction::CreateIndex { id, members },
    )
}

/// `open_round(start_ts, duration_secs)`: keeper only.
pub fn open_round(keeper: &Pubkey, index: &Pubkey, start_ts: i64, duration_secs: u32) -> Instruction {
    ix(
        shadow::accounts::OpenRound {
            keeper: *keeper,
            config: config_pda().0,
            index: *index,
            round: round_pda(index, start_ts).0,
            system_program: SYSTEM,
        },
        shadow::instruction::OpenRound { start_ts, duration_secs },
    )
}

/// `deposit(side, amount)` from `owner_token` (the owner's test-USDC account).
pub fn deposit(
    owner: &Pubkey,
    round: &Pubkey,
    owner_token: &Pubkey,
    side: Side,
    amount: u64,
) -> Instruction {
    ix(
        shadow::accounts::Deposit {
            owner: *owner,
            config: config_pda().0,
            round: *round,
            position: position_pda(round, owner, side).0,
            usdc_mint: mint_pda().0,
            owner_token: *owner_token,
            vault: vault_pda().0,
            token_program: TOKEN,
            system_program: SYSTEM,
        },
        shadow::instruction::Deposit { side, amount },
    )
}

/// `start_round`: permissionless.
pub fn start_round(index: &Pubkey, round: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::StartRound { index: *index, round: *round },
        shadow::instruction::StartRound {},
    )
}

/// `post_step(step_ts, observed_weights, prices, publish_times)`: keeper only.
pub fn post_step(
    keeper: &Pubkey,
    index: &Pubkey,
    step_ts: i64,
    observed_weights: [i32; 3],
    prices: [u64; 3],
    publish_times: [i64; 3],
) -> Instruction {
    ix(
        shadow::accounts::PostStep {
            keeper: *keeper,
            config: config_pda().0,
            index: *index,
        },
        shadow::instruction::PostStep { step_ts, observed_weights, prices, publish_times },
    )
}

/// `settle_round`: permissionless.
pub fn settle_round(index: &Pubkey, round: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::SettleRound { index: *index, round: *round },
        shadow::instruction::SettleRound {},
    )
}

/// `expire_round`: permissionless exit path when `post_step` stops.
pub fn expire_round(index: &Pubkey, round: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::ExpireRound { index: *index, round: *round },
        shadow::instruction::ExpireRound {},
    )
}

/// `claim` for the owner's position on `side`, paid to `owner_token`.
pub fn claim(owner: &Pubkey, round: &Pubkey, side: Side, owner_token: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::Claim {
            owner: *owner,
            config: config_pda().0,
            round: *round,
            position: position_pda(round, owner, side).0,
            usdc_mint: mint_pda().0,
            owner_token: *owner_token,
            vault: vault_pda().0,
            token_program: TOKEN,
        },
        shadow::instruction::Claim {},
    )
}

/// `pause(paused)`: admin only.
pub fn pause(admin: &Pubkey, paused: bool) -> Instruction {
    ix(
        shadow::accounts::Pause { admin: *admin, config: config_pda().0 },
        shadow::instruction::Pause { paused },
    )
}

// ---------------------------------------------------------------- combo instructions

/// `init_feed`: admin only, creates the feed PDA.
pub fn init_feed(admin: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::InitFeed {
            admin: *admin,
            config: config_pda().0,
            feed: feed_pda().0,
            system_program: SYSTEM,
        },
        shadow::instruction::InitFeed {},
    )
}

/// `set_universe(traders)`: admin only, 5..=20 distinct traders.
pub fn set_universe(admin: &Pubkey, traders: Vec<Pubkey>) -> Instruction {
    ix(
        shadow::accounts::SetUniverse {
            admin: *admin,
            config: config_pda().0,
            feed: feed_pda().0,
        },
        shadow::instruction::SetUniverse { traders },
    )
}

/// `post_feed(step_ts, prices, publish_times, weights)`: keeper only.
pub fn post_feed(
    keeper: &Pubkey,
    step_ts: i64,
    prices: [u64; 3],
    publish_times: [i64; 3],
    weights: [[i32; 3]; UNIVERSE_MAX],
) -> Instruction {
    ix(
        shadow::accounts::PostFeed {
            keeper: *keeper,
            config: config_pda().0,
            feed: feed_pda().0,
        },
        shadow::instruction::PostFeed { step_ts, prices, publish_times, weights },
    )
}

/// `open_combo_round(members, start_ts, duration_secs)`: anyone; `payer` pays rent.
/// `members` must be strictly increasing universe slots (the PDA uses these bytes).
pub fn open_combo_round(payer: &Pubkey, members: Vec<u8>, start_ts: i64, duration_secs: u32) -> Instruction {
    let round = combo_round_pda(&members, start_ts).0;
    ix(
        shadow::accounts::OpenComboRound {
            payer: *payer,
            config: config_pda().0,
            feed: feed_pda().0,
            round,
            system_program: SYSTEM,
        },
        shadow::instruction::OpenComboRound { members, start_ts, duration_secs },
    )
}

/// `deposit_combo(side, amount)` from `owner_token` (the owner's test-USDC account).
pub fn deposit_combo(
    owner: &Pubkey,
    round: &Pubkey,
    owner_token: &Pubkey,
    side: Side,
    amount: u64,
) -> Instruction {
    ix(
        shadow::accounts::DepositCombo {
            owner: *owner,
            config: config_pda().0,
            round: *round,
            position: combo_position_pda(round, owner, side).0,
            usdc_mint: mint_pda().0,
            owner_token: *owner_token,
            vault: vault_pda().0,
            token_program: TOKEN,
            system_program: SYSTEM,
        },
        shadow::instruction::DepositCombo { side, amount },
    )
}

fn combo_op(round: &Pubkey) -> shadow::accounts::ComboRoundOp {
    shadow::accounts::ComboRoundOp { feed: feed_pda().0, round: *round }
}

/// `start_combo_round`: permissionless, at or after start_ts.
pub fn start_combo_round(round: &Pubkey) -> Instruction {
    ix(combo_op(round), shadow::instruction::StartComboRound {})
}

/// `settle_combo_round`: permissionless, replays the round from the feed ring.
pub fn settle_combo_round(round: &Pubkey) -> Instruction {
    ix(combo_op(round), shadow::instruction::SettleComboRound {})
}

/// `expire_combo_round`: permissionless, full refunds when the round cannot settle.
pub fn expire_combo_round(round: &Pubkey) -> Instruction {
    ix(combo_op(round), shadow::instruction::ExpireComboRound {})
}

/// `claim_combo` for the owner's combo position on `side`, paid to `owner_token`.
pub fn claim_combo(owner: &Pubkey, round: &Pubkey, side: Side, owner_token: &Pubkey) -> Instruction {
    ix(
        shadow::accounts::ClaimCombo {
            owner: *owner,
            config: config_pda().0,
            round: *round,
            position: combo_position_pda(round, owner, side).0,
            usdc_mint: mint_pda().0,
            owner_token: *owner_token,
            vault: vault_pda().0,
            token_program: TOKEN,
        },
        shadow::instruction::ClaimCombo {},
    )
}

// ---------------------------------------------------------------- decoders

fn decode_borsh<T: AccountDeserialize + Discriminator>(kind: &'static str, data: &[u8]) -> Result<T> {
    if !data.starts_with(T::DISCRIMINATOR) {
        return Err(ClientError::WrongDiscriminator { kind });
    }
    let mut d = data;
    T::try_deserialize(&mut d).map_err(|e| ClientError::Decode { kind, detail: e.to_string() })
}

pub fn decode_config(data: &[u8]) -> Result<Config> {
    decode_borsh("Config", data)
}

pub fn decode_round(data: &[u8]) -> Result<Round> {
    decode_borsh("Round", data)
}

pub fn decode_position(data: &[u8]) -> Result<Position> {
    decode_borsh("Position", data)
}

/// Size of an Index account: 8-byte discriminator + the zero-copy body.
pub const INDEX_ACCOUNT_LEN: usize = 8 + core::mem::size_of::<IndexAccount>();

/// Decodes a zero-copy Index account (copied out, so RPC buffers need no alignment).
pub fn decode_index(data: &[u8]) -> Result<IndexAccount> {
    let kind = "Index";
    if !data.starts_with(IndexAccount::DISCRIMINATOR) {
        return Err(ClientError::WrongDiscriminator { kind });
    }
    let body = data
        .get(8..INDEX_ACCOUNT_LEN)
        .ok_or(ClientError::TooShort { kind, len: data.len(), need: INDEX_ACCOUNT_LEN })?;
    bytemuck::try_pod_read_unaligned::<IndexAccount>(body)
        .map_err(|e| ClientError::Decode { kind, detail: e.to_string() })
}

pub fn decode_combo_round(data: &[u8]) -> Result<ComboRound> {
    decode_borsh("ComboRound", data)
}

pub fn decode_combo_position(data: &[u8]) -> Result<ComboPosition> {
    decode_borsh("ComboPosition", data)
}

/// Size of the Feed account: 8-byte discriminator + the zero-copy body.
pub const FEED_ACCOUNT_LEN: usize = 8 + core::mem::size_of::<Feed>();

/// Decodes the zero-copy Feed account (copied out, boxed: it is about 9.4 KB).
pub fn decode_feed(data: &[u8]) -> Result<Box<Feed>> {
    let kind = "Feed";
    if !data.starts_with(Feed::DISCRIMINATOR) {
        return Err(ClientError::WrongDiscriminator { kind });
    }
    let body = data
        .get(8..FEED_ACCOUNT_LEN)
        .ok_or(ClientError::TooShort { kind, len: data.len(), need: FEED_ACCOUNT_LEN })?;
    let mut feed: Box<Feed> = bytemuck::allocation::zeroed_box();
    bytemuck::bytes_of_mut(feed.as_mut()).copy_from_slice(body);
    Ok(feed)
}

/// Account discriminators, for `getProgramAccounts` memcmp filters.
pub fn discriminator(kind: AccountKind) -> &'static [u8] {
    match kind {
        AccountKind::Config => Config::DISCRIMINATOR,
        AccountKind::Index => IndexAccount::DISCRIMINATOR,
        AccountKind::Round => Round::DISCRIMINATOR,
        AccountKind::Position => Position::DISCRIMINATOR,
        AccountKind::Feed => Feed::DISCRIMINATOR,
        AccountKind::ComboRound => ComboRound::DISCRIMINATOR,
        AccountKind::ComboPosition => ComboPosition::DISCRIMINATOR,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    Config,
    Index,
    Round,
    Position,
    Feed,
    ComboRound,
    ComboPosition,
}

/// Whole test USDC to base units, capped at the program's faucet limit.
pub fn usdc_to_base(whole: u64) -> Result<u64> {
    let base = whole
        .checked_mul(USDC_ONE)
        .ok_or_else(|| ClientError::Input(format!("{whole} USDC overflows u64 base units")))?;
    if base == 0 || base > FAUCET_MAX {
        return Err(ClientError::Input(format!(
            "faucet amount must be 1..={} USDC per call, got {whole}",
            FAUCET_MAX / USDC_ONE
        )));
    }
    Ok(base)
}
