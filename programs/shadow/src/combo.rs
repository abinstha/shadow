//! Round 3 (open combos) rules as plain functions. Instruction handlers call
//! these; host tests (`tests/combo.rs`) call them directly.
//!
//! One shared [`Feed`] holds, for the last `FEED_STEPS` steps, the prices and the
//! weights of every universe trader. A combo round settles by replaying its steps
//! from the feed ring (see [`replay`]). The Index-1 flow in `rules` is untouched.

use anchor_lang::prelude::Pubkey;
use index_math::{
    apply_limit, basket_weights, matched_amount, payout, round_return, step_index, step_return,
    Weights, ASSETS, INDEX_ONE, STEP_SECS,
};

use crate::constants::{
    COMBO_MAX_LEAD_SECS, COMBO_MAX_MEMBERS, COMBO_MAX_SECS, COMBO_MIN_MEMBERS, COMBO_MIN_SECS,
    EXPIRE_AFTER_SECS, FEED_STEPS, LAG_SECS, MAX_PRICE_AGE_SECS, UNIVERSE_MAX, UNIVERSE_MIN,
};
use crate::error::{math, ShadowError};
use crate::rules::{check_admin, check_keeper, check_not_paused, is_step_aligned, RuleResult};
use crate::state::{ComboPosition, ComboRound, Config, Feed, FeedEntry, RoundStatus, Side};

/// Span of the ring in seconds: it holds steps in `(last_ts - FEED_SPAN, last_ts]`.
const FEED_SPAN: i64 = FEED_STEPS as i64 * STEP_SECS;

// ---------------------------------------------------------------- universe

/// `UNIVERSE_MIN..=UNIVERSE_MAX` distinct, non-default pubkeys.
pub fn check_universe(traders: &[Pubkey]) -> RuleResult<()> {
    if !(UNIVERSE_MIN..=UNIVERSE_MAX).contains(&traders.len()) {
        return Err(ShadowError::UniverseSize);
    }
    for (i, t) in traders.iter().enumerate() {
        if *t == Pubkey::default() || traders[..i].contains(t) {
            return Err(ShadowError::UniverseSize);
        }
    }
    Ok(())
}

/// `set_universe(traders)`: admin only, refused while any combo round is Open or Live.
/// Clears the ring, so no round can replay weights of the previous universe.
/// `last_ts` and `last_publish_times` stay, so `post_feed` rules continue.
pub fn set_universe(
    config: &Config,
    signer: &Pubkey,
    feed: &mut Feed,
    traders: &[Pubkey],
) -> RuleResult<()> {
    check_admin(config, signer)?;
    if feed.active_rounds != 0 {
        return Err(ShadowError::ComboRoundsActive);
    }
    check_universe(traders)?;
    feed.universe = [Pubkey::default(); UNIVERSE_MAX];
    feed.universe[..traders.len()].copy_from_slice(traders);
    feed.universe_len = traders.len() as u64;
    feed.universe_epoch = feed.universe_epoch.checked_add(1).ok_or(ShadowError::Overflow)?;
    // Entry by entry: a whole zeroed ring (8.7 KB) would overflow the 4 KB BPF stack.
    for e in feed.entries.iter_mut() {
        *e = bytemuck::Zeroable::zeroed();
    }
    Ok(())
}

// ---------------------------------------------------------------- feed

/// Keeper input for one feed step.
#[derive(Debug, Clone, Copy)]
pub struct FeedInput {
    pub step_ts: i64,
    /// Prices at 1e8 scale, `[SOL, BTC, ETH]`.
    pub prices: [u64; ASSETS],
    pub publish_times: [i64; ASSETS],
    /// Weights in bps per universe slot, observed at `step_ts`.
    pub weights: [Weights; UNIVERSE_MAX],
}

fn feed_slot(ts: i64) -> usize {
    // ts > 0 and step-aligned for every caller that writes; rem_euclid keeps it in range.
    ((ts / STEP_SECS).rem_euclid(FEED_STEPS as i64)) as usize
}

/// `post_feed`: keeper only, blocked by pause. Same input rules as `post_step`:
/// step-aligned, after the last step, not after `now`, prices > 0, publish times
/// non-decreasing per asset, not in the future and at most `MAX_PRICE_AGE_SECS`
/// before `step_ts`.
pub fn post_feed(
    config: &Config,
    signer: &Pubkey,
    feed: &mut Feed,
    input: &FeedInput,
    now: i64,
) -> RuleResult<()> {
    check_keeper(config, signer)?;
    check_not_paused(config)?;
    let t = input.step_ts;
    if !is_step_aligned(t) {
        return Err(ShadowError::NotStepAligned);
    }
    if t <= feed.last_ts {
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
        if input.publish_times[a] < feed.last_publish_times[a] {
            return Err(ShadowError::PublishTimeDecreased);
        }
        if input.publish_times[a] > now {
            return Err(ShadowError::PublishTimeInFuture);
        }
        if input.publish_times[a] < oldest {
            return Err(ShadowError::PriceTooOld);
        }
    }
    feed.entries[feed_slot(t)] = FeedEntry {
        ts: t,
        prices: input.prices,
        weights: input.weights,
    };
    feed.last_ts = t;
    feed.last_publish_times = input.publish_times;
    Ok(())
}

/// The feed entry posted at `ts`, or `None` when no step was posted at `ts`
/// or the ring has moved past it.
pub fn feed_entry_at(feed: &Feed, ts: i64) -> Option<&FeedEntry> {
    if ts <= 0 {
        return None;
    }
    let e = &feed.entries[feed_slot(ts)];
    (e.ts == ts).then_some(e)
}

/// True when the ring no longer holds `start_ts - LAG_SECS` (2 steps): the round
/// can never be replayed, so only `expire_combo_round` applies.
pub fn ring_passed(feed: &Feed, start_ts: i64) -> RuleResult<bool> {
    let oldest_needed = start_ts.checked_sub(LAG_SECS).ok_or(ShadowError::Overflow)?;
    let oldest_held = feed.last_ts.checked_sub(FEED_SPAN).ok_or(ShadowError::Overflow)?;
    Ok(oldest_needed <= oldest_held)
}

// ---------------------------------------------------------------- open

/// 5..=10 universe slots, strictly increasing (so sorted and distinct), each < universe_len.
pub fn check_members(members: &[u8], universe_len: u64) -> RuleResult<()> {
    if !(COMBO_MIN_MEMBERS..=COMBO_MAX_MEMBERS).contains(&members.len()) {
        return Err(ShadowError::ComboMembers);
    }
    if members.windows(2).any(|w| w[0] >= w[1]) {
        return Err(ShadowError::ComboMembers);
    }
    if members.iter().any(|m| u64::from(*m) >= universe_len) {
        return Err(ShadowError::ComboMembers);
    }
    Ok(())
}

/// A multiple of `STEP_SECS` in `[COMBO_MIN_SECS, COMBO_MAX_SECS]`.
pub fn check_combo_duration(duration_secs: u32) -> RuleResult<i64> {
    let d = i64::from(duration_secs);
    if !(COMBO_MIN_SECS..=COMBO_MAX_SECS).contains(&duration_secs) || d % STEP_SECS != 0 {
        return Err(ShadowError::ComboDuration);
    }
    Ok(d)
}

/// `open_combo_round(members, start_ts, duration_secs)`: anyone. Returns the new
/// round and counts it in `feed.active_rounds`.
pub fn open_combo_round(
    feed: &mut Feed,
    members: &[u8],
    start_ts: i64,
    duration_secs: u32,
    now: i64,
    opener: Pubkey,
    bump: u8,
) -> RuleResult<ComboRound> {
    check_members(members, feed.universe_len)?;
    let duration = check_combo_duration(duration_secs)?;
    if !is_step_aligned(start_ts) {
        return Err(ShadowError::NotStepAligned);
    }
    if start_ts <= now {
        return Err(ShadowError::StartNotInFuture);
    }
    let latest = now.checked_add(COMBO_MAX_LEAD_SECS).ok_or(ShadowError::Overflow)?;
    if start_ts > latest {
        return Err(ShadowError::ComboStartTooFar);
    }
    let end_ts = start_ts.checked_add(duration).ok_or(ShadowError::Overflow)?;
    let mut m = [0u8; COMBO_MAX_MEMBERS];
    m[..members.len()].copy_from_slice(members);
    feed.active_rounds = feed.active_rounds.checked_add(1).ok_or(ShadowError::Overflow)?;
    Ok(ComboRound {
        members: m,
        // check_members capped the length at COMBO_MAX_MEMBERS (10).
        members_len: members.len() as u8,
        universe_epoch: feed.universe_epoch,
        opener,
        start_ts,
        end_ts,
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
    })
}

// ---------------------------------------------------------------- deposit + start

/// `deposit_combo`: before `start_ts` only. Returns the position's offset.
pub fn deposit_combo(round: &mut ComboRound, side: Side, amount: u64, now: i64) -> RuleResult<u64> {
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

fn release(feed: &mut Feed) -> RuleResult<()> {
    feed.active_rounds = feed.active_rounds.checked_sub(1).ok_or(ShadowError::Overflow)?;
    Ok(())
}

/// `start_combo_round`: anyone, at or after `start_ts`. Fixes `matched_total`.
/// One side empty: refund-only, settled at once.
pub fn start_combo_round(feed: &mut Feed, round: &mut ComboRound, now: i64) -> RuleResult<()> {
    if round.status != RoundStatus::Open {
        return Err(ShadowError::WrongRoundStatus);
    }
    if now < round.start_ts {
        return Err(ShadowError::RoundNotStarted);
    }
    round.matched_total = round.back_total.min(round.fade_total);
    if round.matched_total == 0 {
        release(feed)?;
        round.refund_only = true;
        round.final_return = 0;
        round.status = RoundStatus::Settled;
        return Ok(());
    }
    round.status = RoundStatus::Live;
    Ok(())
}

// ---------------------------------------------------------------- replay + settle

/// Result of a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replay {
    /// Index value at the last replayed step (1e9 scale, starts at INDEX_ONE).
    pub value: u64,
    /// `round_return(INDEX_ONE, value)`.
    pub final_return: i64,
    /// Steps replayed.
    pub steps: u32,
    /// Steps with rho = 0 because a price entry (t - 1 step or t) is missing.
    pub gap_steps: u32,
    /// Steps with zero exposure because the weights entry (t - 2 steps) is missing.
    pub no_weight_steps: u32,
}

/// Replays the round's steps `t` in `(start_ts, to_ts]` from the feed ring.
///
/// Per step `t`:
/// - basket = equal average of the members' weights observed at `t - 2 steps`
///   (missing entry: zero weights);
/// - limit with `leverage_limit_bps(r)` of this round's return so far
///   (the round starts at `INDEX_ONE`);
/// - `rho` from prices at `t - 1 step` and `t`, clipped ±5% (missing entry: gap, rho = 0);
/// - `value = step_index(value, limited basket, rho)`.
///
/// `on_step(t, value)` sees every step (off-chain history uses it). Fails with
/// `FeedRingPassed` when the ring no longer holds `start_ts - 2 steps`.
/// The caller checks that the feed reached `to_ts` (settle does).
pub fn replay(
    feed: &Feed,
    members: &[u8],
    start_ts: i64,
    to_ts: i64,
    mut on_step: impl FnMut(i64, u64),
) -> RuleResult<Replay> {
    check_members(members, feed.universe_len)?;
    if ring_passed(feed, start_ts)? {
        return Err(ShadowError::FeedRingPassed);
    }
    let mut out = Replay {
        value: INDEX_ONE,
        final_return: 0,
        steps: 0,
        gap_steps: 0,
        no_weight_steps: 0,
    };
    let mut member_w = [[0i32; ASSETS]; COMBO_MAX_MEMBERS];
    let mut t = start_ts.checked_add(STEP_SECS).ok_or(ShadowError::Overflow)?;
    while t <= to_ts {
        let lag_ts = t.checked_sub(LAG_SECS).ok_or(ShadowError::Overflow)?;
        let basket = match feed_entry_at(feed, lag_ts) {
            Some(e) => {
                for (dst, m) in member_w.iter_mut().zip(members) {
                    *dst = e.weights[usize::from(*m)];
                }
                basket_weights(&member_w[..members.len()]).map_err(math("combo basket"))?
            }
            None => {
                out.no_weight_steps = out.no_weight_steps.saturating_add(1);
                [0; ASSETS]
            }
        };
        let r = round_return(INDEX_ONE, out.value).map_err(math("combo round_return"))?;
        let applied = apply_limit(basket, r).map_err(math("combo apply_limit"))?;
        let prev_ts = t.checked_sub(STEP_SECS).ok_or(ShadowError::Overflow)?;
        let mut rho = [0i64; ASSETS];
        match (feed_entry_at(feed, prev_ts), feed_entry_at(feed, t)) {
            (Some(a), Some(b)) => {
                for (i, x) in rho.iter_mut().enumerate() {
                    *x = step_return(a.prices[i], b.prices[i]).map_err(math("combo step_return"))?;
                }
            }
            _ => out.gap_steps = out.gap_steps.saturating_add(1),
        }
        out.value = step_index(out.value, applied, rho).map_err(math("combo step_index"))?;
        out.steps = out.steps.saturating_add(1);
        on_step(t, out.value);
        t = t.checked_add(STEP_SECS).ok_or(ShadowError::Overflow)?;
    }
    out.final_return = round_return(INDEX_ONE, out.value).map_err(math("combo final return"))?;
    Ok(out)
}

/// True when `settle_combo_round` would succeed for a Live round:
/// the feed reached `end_ts` and the ring still holds `start_ts - 2 steps`.
pub fn can_settle(feed: &Feed, round: &ComboRound) -> RuleResult<bool> {
    Ok(feed.last_ts >= round.end_ts && !ring_passed(feed, round.start_ts)?)
}

/// `settle_combo_round`: anyone, after `end_ts`, once the feed reached `end_ts`.
pub fn settle_combo_round(feed: &mut Feed, round: &mut ComboRound, now: i64) -> RuleResult<Replay> {
    if round.status != RoundStatus::Live {
        return Err(ShadowError::WrongRoundStatus);
    }
    if now < round.end_ts || feed.last_ts < round.end_ts {
        return Err(ShadowError::FeedNotReached);
    }
    let out = replay(feed, round.members(), round.start_ts, round.end_ts, |_, _| {})?;
    release(feed)?;
    round.end_value = out.value;
    round.final_return = out.final_return;
    round.status = RoundStatus::Settled;
    Ok(out)
}

/// `expire_combo_round`: anyone. Full refunds when the round cannot settle:
/// the ring passed `start_ts - 2 steps`, or `EXPIRE_AFTER_SECS` (24 h) passed
/// after `end_ts` and the feed never reached `end_ts`. Refused (`ComboCanSettle`)
/// while settle would succeed, so the losing side cannot void a settleable round.
pub fn expire_combo_round(feed: &mut Feed, round: &mut ComboRound, now: i64) -> RuleResult<()> {
    if round.status == RoundStatus::Settled {
        return Err(ShadowError::WrongRoundStatus);
    }
    if can_settle(feed, round)? {
        return Err(ShadowError::ComboCanSettle);
    }
    if !ring_passed(feed, round.start_ts)? {
        let deadline = round
            .end_ts
            .checked_add(EXPIRE_AFTER_SECS)
            .ok_or(ShadowError::Overflow)?;
        if now < deadline {
            return Err(ShadowError::ExpiryNotReached);
        }
    }
    release(feed)?;
    round.refund_only = true;
    round.final_return = 0;
    round.status = RoundStatus::Settled;
    Ok(())
}

// ---------------------------------------------------------------- claim

/// Amount owed: matched payout (index-math `payout`) plus refund, or the full
/// deposit for a refund-only round. Same rule as `rules::claim_amount`.
pub fn combo_claim_amount(round: &ComboRound, position: &ComboPosition) -> RuleResult<u64> {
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

/// `claim_combo`: marks the position claimed and returns the amount to pay.
pub fn claim_combo(round: &mut ComboRound, position: &mut ComboPosition) -> RuleResult<u64> {
    if round.status != RoundStatus::Settled {
        return Err(ShadowError::WrongRoundStatus);
    }
    if position.claimed {
        return Err(ShadowError::AlreadyClaimed);
    }
    let pay = combo_claim_amount(round, position)?;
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
