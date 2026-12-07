//! Business rules as plain functions. Instruction handlers call these; host tests
//! call them directly. No Solana runtime is needed here.

use anchor_lang::prelude::Pubkey;
use index_math::{
    apply_combined_limit, matched_amount, payout, round_return, step_index, step_return, Weights,
    ASSETS, STEP_SECS,
};

use crate::constants::{
    EXPIRE_AFTER_SECS, FAUCET_MAX, LAG_SECS, MAX_MEMBERS, MAX_PRICE_AGE_SECS, MAX_ROUND_SECS,
    MIN_ROUND_SECS, ROUND_SECS, ROUND_SLOTS, VALUE_RING, WEIGHT_RING,
};
use crate::error::{math, ShadowError};
use crate::state::{Config, IndexAccount, Position, Round, RoundSlot, RoundStatus, Side};

pub type RuleResult<T> = core::result::Result<T, ShadowError>;

// ---------------------------------------------------------------- access checks

pub fn check_keeper(config: &Config, signer: &Pubkey) -> RuleResult<()> {
    if config.keeper != *signer {
        return Err(ShadowError::NotKeeper);
    }
    Ok(())
}

pub fn check_admin(config: &Config, signer: &Pubkey) -> RuleResult<()> {
    if config.admin != *signer {
        return Err(ShadowError::NotAdmin);
    }
    Ok(())
}

pub fn check_not_paused(config: &Config) -> RuleResult<()> {
    if config.paused {
        return Err(ShadowError::Paused);
    }
    Ok(())
}

pub fn check_faucet_amount(amount: u64) -> RuleResult<()> {
    if amount == 0 || amount > FAUCET_MAX {
        return Err(ShadowError::FaucetAmount);
    }
    Ok(())
}

pub fn is_step_aligned(ts: i64) -> bool {
    ts > 0 && ts % STEP_SECS == 0
}

// ---------------------------------------------------------------- index

/// Sets the informational member list of a fresh index.
pub fn init_index(index: &mut IndexAccount, members: &[Pubkey]) -> RuleResult<()> {
    if members.len() > MAX_MEMBERS {
        return Err(ShadowError::TooManyMembers);
    }
    for (slot, m) in index.members.iter_mut().zip(members) {
        *slot = *m;
    }
    index.members_len = members.len() as u64;
    Ok(())
}

/// Keeper input for one step.
#[derive(Debug, Clone, Copy)]
pub struct StepInput {
    pub step_ts: i64,
    /// Weights observed at `step_ts`. They apply to the step at `step_ts + LAG_SECS`.
    pub observed_weights: Weights,
    /// Prices at 1e8 scale, `[SOL, BTC, ETH]`.
    pub prices: [u64; ASSETS],
    pub publish_times: [i64; ASSETS],
}

/// What one step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepOutcome {
    /// True when this step follows the last one by exactly STEP_SECS.
    /// False for the first step and after a gap: then rho is 0.
    pub contiguous: bool,
    /// Weights observed at `step_ts - LAG_SECS`, before the limit (zero if none).
    pub lagged: Weights,
    /// Weights after the combined live-round limit.
    pub applied: Weights,
    pub limit_bps: u32,
    pub rho: [i64; ASSETS],
    pub value: u64,
}

fn weight_slot(ts: i64) -> usize {
    // ts > 0 and step-aligned, so the quotient is non-negative.
    ((ts / STEP_SECS).rem_euclid(WEIGHT_RING as i64)) as usize
}

/// Weights observed at `ts`, or `None` when no step was posted at `ts`.
pub fn observed_weights_at(index: &IndexAccount, ts: i64) -> Option<Weights> {
    if ts <= 0 {
        return None;
    }
    let s = &index.weight_ring[weight_slot(ts)];
    (s.ts == ts).then_some(s.w)
}

/// Returns of the rounds that are live during the move `(last_step_ts, step_ts]`:
/// start value captured at or before `last_step_ts` and `end_ts >= step_ts`.
pub fn live_returns(
    index: &IndexAccount,
    step_ts: i64,
    out: &mut [i64; ROUND_SLOTS],
) -> RuleResult<usize> {
    let mut n = 0usize;
    for s in index.rounds.iter() {
        if s.used == 1 && s.has_start == 1 && s.start_ts <= index.last_step_ts && s.end_ts >= step_ts
        {
            out[n] = round_return(s.start_value, index.value).map_err(math("live round return"))?;
            n += 1;
        }
    }
    Ok(n)
}

/// `post_step`: validates keeper input, applies lag, clip and the combined
/// live-round limit, and advances the index.
///
/// Step numbering: step k is the post at `step_ts = t_k`; it moves the index over
/// `(t_{k-1}, t_k]`. Weights observed at step k apply to step k + LAG_STEPS.
/// A gap (`step_ts > last + STEP_SECS`) contributes rho = 0, so the value stays
/// constant over the gap. The first step only records prices.
pub fn post_step(index: &mut IndexAccount, input: &StepInput, now: i64) -> RuleResult<StepOutcome> {
    let t = input.step_ts;
    if !is_step_aligned(t) {
        return Err(ShadowError::NotStepAligned);
    }
    if t <= index.last_step_ts {
        return Err(ShadowError::StepNotAfterLast);
    }
    if t > now {
        return Err(ShadowError::StepInFuture);
    }
    let oldest = t.checked_sub(MAX_PRICE_AGE_SECS).ok_or(ShadowError::Overflow)?;
    for a in 0..ASSETS {
        if input.prices[a] == 0 {
            return Err(ShadowError::ZeroPrice);
        }
        if input.publish_times[a] < index.last_publish_times[a] {
            return Err(ShadowError::PublishTimeDecreased);
        }
        if input.publish_times[a] > now {
            return Err(ShadowError::PublishTimeInFuture);
        }
        if input.publish_times[a] < oldest {
            return Err(ShadowError::PriceTooOld);
        }
    }

    let first = index.last_step_ts == 0;
    let contiguous = !first
        && index
            .last_step_ts
            .checked_add(STEP_SECS)
            .ok_or(ShadowError::Overflow)?
            == t;

    let lag_ts = t.checked_sub(LAG_SECS).ok_or(ShadowError::Overflow)?;
    // Lag rule: weights apply only if a step was posted exactly LAG_SECS ago.
    // No observation at that step (first steps, or after a gap) means zero
    // exposure for this step. `outcome.lagged` reports what was used.
    let lagged = observed_weights_at(index, lag_ts).unwrap_or([0; ASSETS]);

    let mut outcome = StepOutcome {
        contiguous,
        lagged,
        applied: [0; ASSETS],
        limit_bps: 0,
        rho: [0; ASSETS],
        value: index.value,
    };

    if contiguous {
        let mut rets = [0i64; ROUND_SLOTS];
        let n = live_returns(index, t, &mut rets)?;
        let live = &rets[..n];
        outcome.limit_bps =
            index_math::combined_limit_bps(live).map_err(math("combined_limit_bps"))?;
        outcome.applied = apply_combined_limit(lagged, live).map_err(math("apply_combined_limit"))?;
        for a in 0..ASSETS {
            outcome.rho[a] =
                step_return(index.last_prices[a], input.prices[a]).map_err(math("step_return"))?;
        }
        outcome.value =
            step_index(index.value, outcome.applied, outcome.rho).map_err(math("step_index"))?;
    }

    // Commit.
    index.value = outcome.value;
    index.last_step_ts = t;
    index.last_prices = input.prices;
    index.last_publish_times = input.publish_times;
    index.last_applied = outcome.applied;

    let ws = &mut index.weight_ring[weight_slot(t)];
    ws.ts = t;
    ws.w = input.observed_weights;

    let head = (index.value_head as usize) % VALUE_RING;
    index.value_ring[head].ts = t;
    index.value_ring[head].value = outcome.value;
    index.value_head = ((head + 1) % VALUE_RING) as u64;
    // Count of filled ring slots, capped at the ring length.
    index.value_len = index.value_len.saturating_add(1).min(VALUE_RING as u64);

    // Capture round start and end values. With the gap rule the value is constant
    // between the last step and t, so it is the value at every ts in (last, t].
    for s in index.rounds.iter_mut() {
        if s.used != 1 {
            continue;
        }
        if s.has_start == 0 && s.start_ts <= t {
            s.start_value = outcome.value;
            s.has_start = 1;
        }
        if s.has_start == 1 && s.has_end == 0 && s.end_ts <= t {
            s.end_value = outcome.value;
            s.has_end = 1;
        }
    }

    Ok(outcome)
}

fn find_slot(index: &IndexAccount, start_ts: i64) -> Option<usize> {
    index
        .rounds
        .iter()
        .position(|s| s.used == 1 && s.start_ts == start_ts)
}

/// Checks `duration_secs`: a multiple of `STEP_SECS` in `[MIN_ROUND_SECS, MAX_ROUND_SECS]`.
/// A step multiple keeps `end_ts` step-aligned, so `post_step` lands on it exactly.
pub fn check_round_duration(duration_secs: u32) -> RuleResult<i64> {
    let d = i64::from(duration_secs);
    if !(MIN_ROUND_SECS..=MAX_ROUND_SECS).contains(&duration_secs) || d % STEP_SECS != 0 {
        return Err(ShadowError::RoundDuration);
    }
    Ok(d)
}

/// `open_round(start_ts, duration_secs)`: registers a round on the index.
/// Returns `end_ts = start_ts + duration_secs`.
///
/// Slot use: a round holds its slot from here until `start_round` (refund-only),
/// `settle_round` or `expire_round` frees it. Rounds that ended but are not
/// settled keep the slot; when all `ROUND_SLOTS` are held this fails with
/// `RoundSlotsFull` until a settle frees one.
pub fn open_round(
    index: &mut IndexAccount,
    start_ts: i64,
    duration_secs: u32,
    now: i64,
) -> RuleResult<i64> {
    let duration = check_round_duration(duration_secs)?;
    if !is_step_aligned(start_ts) {
        return Err(ShadowError::NotStepAligned);
    }
    if start_ts <= now || start_ts <= index.last_step_ts {
        return Err(ShadowError::StartNotInFuture);
    }
    if find_slot(index, start_ts).is_some() {
        return Err(ShadowError::RoundExists);
    }
    let end_ts = start_ts.checked_add(duration).ok_or(ShadowError::Overflow)?;
    let free = index
        .rounds
        .iter()
        .position(|s| s.used == 0)
        .ok_or(ShadowError::RoundSlotsFull)?;
    index.rounds[free] = RoundSlot {
        start_ts,
        end_ts,
        start_value: 0,
        end_value: 0,
        used: 1,
        has_start: 0,
        has_end: 0,
        _pad: [0; 5],
    };
    Ok(end_ts)
}

/// `open_round` with a 24 h round (`ROUND_SECS`). Returns `end_ts`.
/// shortcut: kept so the keeper's dry-run (`crates/keeper/src/engine.rs`) still
/// compiles; the permanent fix is the keeper calling `open_round` with its duration.
pub fn register_round(index: &mut IndexAccount, start_ts: i64, now: i64) -> RuleResult<i64> {
    // ROUND_SECS is MAX_ROUND_SECS as i64, so the cast is exact.
    open_round(index, start_ts, ROUND_SECS as u32, now)
}

// ---------------------------------------------------------------- rounds

/// `deposit`: returns the new position's offset and updates the side total.
pub fn deposit(round: &mut Round, side: Side, amount: u64, now: i64) -> RuleResult<u64> {
    if round.status != RoundStatus::Open {
        return Err(ShadowError::WrongRoundStatus);
    }
    if now >= round.start_ts {
        return Err(ShadowError::DepositClosed);
    }
    if amount == 0 {
        return Err(ShadowError::ZeroAmount);
    }
    let total = match side {
        Side::Back => &mut round.back_total,
        Side::Fade => &mut round.fade_total,
    };
    let offset = *total;
    *total = offset.checked_add(amount).ok_or(ShadowError::Overflow)?;
    round.positions = round.positions.checked_add(1).ok_or(ShadowError::Overflow)?;
    Ok(offset)
}

/// `start_round`: fixes matched_total and the start value. If one side is empty
/// the round becomes refund-only and settles at once (its slot is freed).
pub fn start_round(index: &mut IndexAccount, round: &mut Round, now: i64) -> RuleResult<()> {
    if round.status != RoundStatus::Open {
        return Err(ShadowError::WrongRoundStatus);
    }
    if now < round.start_ts {
        return Err(ShadowError::RoundNotStarted);
    }
    let i = find_slot(index, round.start_ts).ok_or(ShadowError::RoundNotRegistered)?;
    round.matched_total = round.back_total.min(round.fade_total);
    if round.matched_total == 0 {
        round.refund_only = true;
        round.final_return = 0;
        round.status = RoundStatus::Settled;
        index.rounds[i] = bytemuck::Zeroable::zeroed();
        return Ok(());
    }
    let s = &index.rounds[i];
    if s.has_start != 1 {
        return Err(ShadowError::StartValueMissing);
    }
    round.start_value = s.start_value;
    round.status = RoundStatus::Live;
    Ok(())
}

/// `settle_round`: stores the end value and final return, frees the slot.
pub fn settle_round(index: &mut IndexAccount, round: &mut Round) -> RuleResult<()> {
    if round.status != RoundStatus::Live {
        return Err(ShadowError::WrongRoundStatus);
    }
    let i = find_slot(index, round.start_ts).ok_or(ShadowError::RoundNotRegistered)?;
    let s = &index.rounds[i];
    if s.has_end != 1 {
        return Err(ShadowError::EndValueMissing);
    }
    round.end_value = s.end_value;
    round.final_return =
        round_return(round.start_value, round.end_value).map_err(math("final round_return"))?;
    round.status = RoundStatus::Settled;
    index.rounds[i] = bytemuck::Zeroable::zeroed();
    Ok(())
}

/// `expire_round`: the exit path when `post_step` stops. Permissionless.
///
/// An Open round whose start value is still missing `EXPIRE_AFTER_SECS` after
/// `start_ts`, or a Live round whose end value is still missing
/// `EXPIRE_AFTER_SECS` after `end_ts`, becomes refund-only: every position gets
/// its full deposit back. A captured value means the normal path works, so
/// expiry is refused (the losing side cannot void a round that can settle).
pub fn expire_round(index: &mut IndexAccount, round: &mut Round, now: i64) -> RuleResult<()> {
    let i = match round.status {
        RoundStatus::Open | RoundStatus::Live => {
            find_slot(index, round.start_ts).ok_or(ShadowError::RoundNotRegistered)?
        }
        RoundStatus::Settled => return Err(ShadowError::WrongRoundStatus),
    };
    let s = &index.rounds[i];
    let (missing_since, captured) = match round.status {
        RoundStatus::Open => (round.start_ts, s.has_start == 1),
        _ => (round.end_ts, s.has_end == 1),
    };
    if captured {
        return Err(ShadowError::ValueCaptured);
    }
    let deadline = missing_since
        .checked_add(EXPIRE_AFTER_SECS)
        .ok_or(ShadowError::Overflow)?;
    if now < deadline {
        return Err(ShadowError::ExpiryNotReached);
    }
    round.refund_only = true;
    round.final_return = 0;
    round.status = RoundStatus::Settled;
    index.rounds[i] = bytemuck::Zeroable::zeroed();
    Ok(())
}

/// Amount owed to a position: matched payout plus refund.
/// A refund-only round (one side empty at start, or expired) returns the full deposit.
pub fn claim_amount(round: &Round, position: &Position) -> RuleResult<u64> {
    if round.refund_only {
        return Ok(position.amount);
    }
    let matched = matched_amount(position.offset, position.amount, round.matched_total);
    let refund = position
        .amount
        .checked_sub(matched)
        .ok_or(ShadowError::Overflow)?;
    let won = payout(matched, position.side.into(), round.final_return).map_err(math("payout"))?;
    won.checked_add(refund).ok_or(ShadowError::Overflow)
}

/// `claim`: marks the position claimed and returns the amount to pay from the vault.
pub fn claim(round: &mut Round, position: &mut Position) -> RuleResult<u64> {
    if round.status != RoundStatus::Settled {
        return Err(ShadowError::WrongRoundStatus);
    }
    if position.claimed {
        return Err(ShadowError::AlreadyClaimed);
    }
    let pay = claim_amount(round, position)?;
    let deposits = round
        .back_total
        .checked_add(round.fade_total)
        .ok_or(ShadowError::Overflow)?;
    let paid = round.paid_out.checked_add(pay).ok_or(ShadowError::Overflow)?;
    if paid > deposits {
        return Err(ShadowError::PayoutExceedsDeposits);
    }
    round.paid_out = paid;
    position.claimed = true;
    Ok(pay)
}
