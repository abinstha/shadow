//! Program constants. Math constants come from `index_math`.

use index_math::{LAG_STEPS, STEP_SECS};

/// Test USDC has 6 decimals, like mainnet USDC.
pub const USDC_DECIMALS: u8 = 6;
/// One test USDC in base units.
pub const USDC_ONE: u64 = 1_000_000;
/// Most test USDC one faucet call can mint: 1,000 USDC.
pub const FAUCET_MAX: u64 = 1_000 * USDC_ONE;

/// Shortest round `open_round` accepts: 5 minutes (a judge sees a full round in one sitting).
pub const MIN_ROUND_SECS: u32 = 300;
/// Longest round `open_round` accepts: 24 hours.
pub const MAX_ROUND_SECS: u32 = 86_400;
/// Round length used by `rules::register_round` (24 h, the keeper dry-run's length).
pub const ROUND_SECS: i64 = MAX_ROUND_SECS as i64;
/// Oldest accepted price: `publish_time >= step_ts - MAX_PRICE_AGE_SECS` (2 steps).
/// An older price would hold rho at 0 and then land a lumped move in one step.
pub const MAX_PRICE_AGE_SECS: i64 = 120;
/// Exit path when `post_step` stops (keeper lost, down, or pause left on):
/// `expire_round` refunds every deposit once this long has passed after the
/// missing value's timestamp (`start_ts` for an Open round, `end_ts` for a Live one).
pub const EXPIRE_AFTER_SECS: i64 = 86_400;
/// Most trader pubkeys stored on an index (informational).
pub const MAX_MEMBERS: usize = 10;
/// Weight ring length: the weights of steps k, k-1 and k-2 are kept.
pub const WEIGHT_RING: usize = LAG_STEPS as usize + 1;
/// Recent (ts, value) pairs kept on the index.
pub const VALUE_RING: usize = 64;
/// Round slots per index: opened, live and ended-but-unsettled rounds.
/// `index_math::MAX_LIVE_ROUNDS` (25) live rounds plus room for rounds opened
/// ahead of their start and rounds waiting for `settle_round`.
pub const ROUND_SLOTS: usize = 32;

/// Seconds between the step whose weights are observed and the step they apply to.
pub const LAG_SECS: i64 = LAG_STEPS as i64 * STEP_SECS;

pub const CONFIG_SEED: &[u8] = b"config";
pub const MINT_SEED: &[u8] = b"usdc_mint";
pub const VAULT_SEED: &[u8] = b"vault";
pub const INDEX_SEED: &[u8] = b"index";
pub const ROUND_SEED: &[u8] = b"round";
pub const POSITION_SEED: &[u8] = b"position";

// ---------------------------------------------------------------- Round 3: open combos

/// Traders users may pick from (Feed universe size).
pub const UNIVERSE_MAX: usize = 20;
/// Fewest traders `set_universe` accepts: one combo needs `COMBO_MIN_MEMBERS`.
pub const UNIVERSE_MIN: usize = COMBO_MIN_MEMBERS;
/// Feed ring length in steps. Slot = (ts / STEP_SECS) % FEED_STEPS.
pub const FEED_STEPS: usize = 32;
/// Fewest members in one combo.
pub const COMBO_MIN_MEMBERS: usize = 5;
/// Most members in one combo.
pub const COMBO_MAX_MEMBERS: usize = 10;
/// Shortest combo round: 5 minutes.
pub const COMBO_MIN_SECS: u32 = 300;
/// Longest combo round: 20 minutes (20 replay steps; the ring of 32 must hold
/// `start_ts - LAG_SECS ..= end_ts` at settle time).
pub const COMBO_MAX_SECS: u32 = 1_200;
/// Latest start `open_combo_round` accepts: `start_ts <= now + COMBO_MAX_LEAD_SECS`.
/// Anyone may open a combo round, and `set_universe` waits for every Open or Live
/// round, so an unbounded start time would block `set_universe` for ever.
pub const COMBO_MAX_LEAD_SECS: i64 = 3_600;

pub const FEED_SEED: &[u8] = b"feed";
pub const COMBO_SEED: &[u8] = b"combo";
pub const COMBO_POSITION_SEED: &[u8] = b"combo_position";
