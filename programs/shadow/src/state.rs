//! Account layouts.

use anchor_lang::prelude::*;
use index_math::{Weights, ASSETS, INDEX_ONE};

use crate::constants::{
    COMBO_MAX_MEMBERS, FEED_STEPS, MAX_MEMBERS, ROUND_SLOTS, UNIVERSE_MAX, VALUE_RING, WEIGHT_RING,
};

// Anchor's IDL generator cannot describe the `index_math::Weights` alias, so account,
// event and instruction types spell it out as `[i32; 3]`. This keeps the two in step.
const _: () = assert!(ASSETS == 3);
const _: fn(Weights) -> [i32; 3] = |w| w;

/// Global settings. PDA seeds: `["config"]`.
/// The config PDA is the mint authority of test USDC and the owner of the vault.
#[account]
#[derive(InitSpace, Debug)]
pub struct Config {
    pub admin: Pubkey,
    pub keeper: Pubkey,
    pub usdc_mint: Pubkey,
    pub vault: Pubkey,
    pub paused: bool,
    pub bump: u8,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, Debug, InitSpace)]
pub enum Side {
    Back,
    Fade,
}

impl Side {
    pub fn seed(self) -> u8 {
        match self {
            Side::Back => 0,
            Side::Fade => 1,
        }
    }
}

impl From<Side> for index_math::Side {
    fn from(s: Side) -> Self {
        match s {
            Side::Back => index_math::Side::Back,
            Side::Fade => index_math::Side::Fade,
        }
    }
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, Debug, InitSpace)]
pub enum RoundStatus {
    /// Accepting deposits until `start_ts`.
    Open,
    /// Started: matched_total and start_value are fixed.
    Live,
    /// Final: claims are open.
    Settled,
}

/// One 24-hour round on one index.
/// PDA seeds: `["round", index, start_ts as i64 little-endian]`.
#[account]
#[derive(InitSpace, Debug)]
pub struct Round {
    pub index: Pubkey,
    pub start_ts: i64,
    pub end_ts: i64,
    pub start_value: u64,
    pub end_value: u64,
    pub back_total: u64,
    pub fade_total: u64,
    pub matched_total: u64,
    /// Round return at 1e9 scale. Set by `settle_round`.
    pub final_return: i64,
    pub status: RoundStatus,
    /// True when one side was empty at start: every position gets its full refund.
    pub refund_only: bool,
    /// Sum of all claims paid so far. Never exceeds `back_total + fade_total`.
    pub paid_out: u64,
    pub positions: u32,
    pub bump: u8,
}

impl Round {
    pub fn new(index: Pubkey, start_ts: i64, end_ts: i64, bump: u8) -> Self {
        Self {
            index,
            start_ts,
            end_ts,
            start_value: 0,
            end_value: 0,
            back_total: 0,
            fade_total: 0,
            matched_total: 0,
            final_return: 0,
            status: RoundStatus::Open,
            refund_only: false,
            paid_out: 0,
            positions: 0,
            bump,
        }
    }
}

/// One deposit. PDA seeds: `["position", round, owner, [side as u8]]`
/// (Back = 0, Fade = 1). So each wallet has at most one position per side per round.
#[account]
#[derive(InitSpace, Debug)]
pub struct Position {
    pub owner: Pubkey,
    pub round: Pubkey,
    pub side: Side,
    pub amount: u64,
    /// Side total before this deposit (time priority for matching).
    pub offset: u64,
    pub claimed: bool,
    pub bump: u8,
}

/// Weights observed at `ts`. `ts == 0` means the slot is empty.
#[zero_copy]
#[derive(Debug, PartialEq, Eq)]
pub struct WeightSlot {
    pub ts: i64,
    pub w: [i32; 3],
    pub _pad: i32,
}

/// One index value at a step.
#[zero_copy]
#[derive(Debug, PartialEq, Eq)]
pub struct ValuePoint {
    pub ts: i64,
    pub value: u64,
}

/// A round registered on the index. The program captures the round's start and end
/// values in `post_step`, so start/settle never depend on how quickly they are called.
#[zero_copy]
#[derive(Debug, PartialEq, Eq)]
pub struct RoundSlot {
    pub start_ts: i64,
    pub end_ts: i64,
    pub start_value: u64,
    pub end_value: u64,
    pub used: u8,
    pub has_start: u8,
    pub has_end: u8,
    pub _pad: [u8; 5],
}

/// One index. PDA seeds: `["index", id as u64 little-endian]`. Zero-copy (about 2.6 KB).
#[account(zero_copy)]
#[derive(Debug)]
pub struct IndexAccount {
    pub id: u64,
    /// Trader pubkeys (informational). Only the first `members_len` are set.
    pub members: [Pubkey; MAX_MEMBERS],
    pub members_len: u64,
    /// Current index value at 1e9 scale.
    pub value: u64,
    /// Timestamp of the last posted step. 0 means no step yet.
    pub last_step_ts: i64,
    /// Last prices at 1e8 scale, order `[SOL, BTC, ETH]`.
    pub last_prices: [u64; ASSETS],
    pub last_publish_times: [i64; ASSETS],
    /// Weights applied in the last step (after lag and limit), for clients.
    pub last_applied: [i32; 3],
    pub _pad0: i32,
    /// Ring of observed weights. Slot = (ts / STEP_SECS) % WEIGHT_RING.
    pub weight_ring: [WeightSlot; WEIGHT_RING],
    /// Ring of the last `VALUE_RING` (ts, value) pairs. `value_head` is the next write slot.
    pub value_ring: [ValuePoint; VALUE_RING],
    pub value_head: u64,
    pub value_len: u64,
    pub rounds: [RoundSlot; ROUND_SLOTS],
    pub bump: u8,
    pub _pad1: [u8; 7],
}

impl IndexAccount {
    /// Fresh index state (also used by host tests).
    pub fn fresh(id: u64, bump: u8) -> Self {
        let mut s: Self = bytemuck::Zeroable::zeroed();
        s.id = id;
        s.value = INDEX_ONE;
        s.bump = bump;
        s
    }

    pub fn members(&self) -> &[Pubkey] {
        // members_len is written only by `rules::init_index`, which caps it at MAX_MEMBERS.
        let n = self.members_len.min(MAX_MEMBERS as u64) as usize;
        &self.members[..n]
    }

    /// Exact lookup of the index value at a step timestamp in the recent ring.
    /// `None` when the step is not in the last `VALUE_RING` posted steps.
    pub fn value_at(&self, ts: i64) -> Option<u64> {
        if ts <= 0 {
            return None;
        }
        self.value_ring.iter().find(|p| p.ts == ts).map(|p| p.value)
    }
}

// ---------------------------------------------------------------- Round 3: open combos

/// One feed step: prices and every universe trader's weights observed at `ts`.
/// `ts == 0` means the slot is empty.
#[zero_copy]
#[derive(Debug, PartialEq, Eq)]
pub struct FeedEntry {
    pub ts: i64,
    /// Prices at 1e8 scale, `[SOL, BTC, ETH]`.
    pub prices: [u64; 3],
    /// Weights in bps per universe slot, observed at `ts`. Slots >= `universe_len` are unused.
    pub weights: [[i32; 3]; UNIVERSE_MAX],
}

/// The shared combo feed. PDA seeds: `["feed"]`. Zero-copy, under the 10,240-byte
/// limit of an account created by CPI.
#[account(zero_copy)]
#[derive(Debug)]
pub struct Feed {
    /// Phoenix trader accounts users may pick, one per owner (keeper ranking).
    pub universe: [Pubkey; UNIVERSE_MAX],
    pub universe_len: u64,
    /// Incremented by every `set_universe`. Combo rounds record it.
    pub universe_epoch: u64,
    /// Timestamp of the last `post_feed`. 0 means none yet.
    pub last_ts: i64,
    pub last_publish_times: [i64; 3],
    /// Combo rounds in status Open or Live. `set_universe` needs 0.
    pub active_rounds: u64,
    /// Ring of the last `FEED_STEPS` steps. Slot = (ts / STEP_SECS) % FEED_STEPS.
    pub entries: [FeedEntry; FEED_STEPS],
    pub bump: u8,
    pub _pad: [u8; 7],
}

impl Feed {
    /// Fresh feed state (also used by host tests).
    pub fn fresh(bump: u8) -> Self {
        let mut s: Self = bytemuck::Zeroable::zeroed();
        s.bump = bump;
        s
    }

    pub fn universe(&self) -> &[Pubkey] {
        // universe_len is written only by `combo::set_universe`, which caps it at UNIVERSE_MAX.
        let n = self.universe_len.min(UNIVERSE_MAX as u64) as usize;
        &self.universe[..n]
    }
}

/// One combo round: Back or Fade an equal-weight basket of 5..=10 universe traders.
/// PDA seeds: `["combo", members (members_len bytes, sorted), start_ts as i64 LE]`.
#[account]
#[derive(InitSpace, Debug)]
pub struct ComboRound {
    /// Universe slots, strictly increasing. Only the first `members_len` are set.
    pub members: [u8; COMBO_MAX_MEMBERS],
    pub members_len: u8,
    /// `Feed.universe_epoch` when the round opened (which universe the slots index).
    pub universe_epoch: u64,
    /// Who paid the rent.
    pub opener: Pubkey,
    pub start_ts: i64,
    pub end_ts: i64,
    /// Replayed index value at `end_ts` (1e9 scale, starts at INDEX_ONE). Set by settle.
    pub end_value: u64,
    pub back_total: u64,
    pub fade_total: u64,
    pub matched_total: u64,
    /// Round return at 1e9 scale. Set by `settle_combo_round`.
    pub final_return: i64,
    pub status: RoundStatus,
    /// True when one side was empty at start, or the round expired: full refunds.
    pub refund_only: bool,
    /// Sum of all claims paid so far. Never exceeds `back_total + fade_total`.
    pub paid_out: u64,
    pub positions: u32,
    pub bump: u8,
}

impl ComboRound {
    pub fn members(&self) -> &[u8] {
        let n = usize::from(self.members_len).min(COMBO_MAX_MEMBERS);
        &self.members[..n]
    }
}

/// One deposit in a combo round.
/// PDA seeds: `["combo_position", round, owner, [side as u8]]` (Back = 0, Fade = 1).
#[account]
#[derive(InitSpace, Debug)]
pub struct ComboPosition {
    pub owner: Pubkey,
    pub round: Pubkey,
    pub side: Side,
    pub amount: u64,
    /// Side total before this deposit (time priority for matching).
    pub offset: u64,
    pub claimed: bool,
    pub bump: u8,
}
