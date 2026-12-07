//! Shadow index and payout math (design I: taper 5% + step clip 5%).
//!
//! Integers only. No floats, no allocation, checked arithmetic. Every formula is
//! documented in this crate's README.md. The public API is the contract in PLAN.md,
//! plus `MAX_LIVE_ROUNDS`, `combined_limit_bps`, `scale_to_limit` and
//! `apply_combined_limit` for overlapping live rounds that share one index.
//!
//! Scales:
//! - price `u64` at 1e8
//! - weight `i32` in basis points (`WEIGHT_ONE` = 10_000 = 1x)
//! - index value `u64` at 1e9 (`INDEX_ONE`)
//! - return `r` and step return `rho` `i64` at 1e9 (`RET_ONE`)
//! - stake and payout `u64` in USDC base units
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

use core::fmt;

pub const ASSETS: usize = 3;
pub const STEP_SECS: i64 = 60;
pub const LAG_STEPS: u64 = 2;
pub const INDEX_ONE: u64 = 1_000_000_000;
pub const RET_ONE: i64 = 1_000_000_000;
pub const WEIGHT_ONE: i32 = 10_000;

/// Most rounds that can be live on one index at the same time
/// (24 hourly rounds of 24 hours, plus one that is settling).
pub const MAX_LIVE_ROUNDS: usize = 25;

/// Step-return clip: 5% at `RET_ONE` scale. Also the taper constant `j`.
pub const STEP_CLIP: i64 = 50_000_000;
/// Round-return cap: 20% at `RET_ONE` scale. Payouts saturate here and the
/// leverage limit keeps `|r|` strictly below it.
pub const RETURN_CAP: i64 = 200_000_000;
/// Payout slope: Back gets `a * (1 + PAYOUT_K * r)`. `PAYOUT_K * RETURN_CAP = RET_ONE`.
pub const PAYOUT_K: i64 = 5;
/// Gross leverage cap: 2x in basis points.
pub const MAX_LEVERAGE_BPS: u32 = 20_000;

pub type Weights = [i32; ASSETS];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Back,
    Fade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MathError {
    Overflow,
    ZeroPrice,
    DivByZero,
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            MathError::Overflow => "index-math: arithmetic overflow or result out of range",
            MathError::ZeroPrice => "index-math: price is zero",
            MathError::DivByZero => "index-math: division by zero (zero start value or empty input)",
        };
        f.write_str(msg)
    }
}

#[cfg(feature = "std")]
impl std::error::Error for MathError {}

const WEIGHT_ONE_I128: i128 = WEIGHT_ONE as i128;
const RET_ONE_I128: i128 = RET_ONE as i128;

/// `rho = clamp((p_next - p_now) / p_now, -5%, +5%)` at 1e9 scale.
/// The quotient truncates toward zero. A zero price on either side is an error.
pub fn step_return(p_now: u64, p_next: u64) -> Result<i64, MathError> {
    if p_now == 0 || p_next == 0 {
        return Err(MathError::ZeroPrice);
    }
    let diff = i128::from(p_next) - i128::from(p_now);
    let raw = diff
        .checked_mul(RET_ONE_I128)
        .ok_or(MathError::Overflow)?
        .checked_div(i128::from(p_now))
        .ok_or(MathError::DivByZero)?;
    let clipped = raw.clamp(-i128::from(STEP_CLIP), i128::from(STEP_CLIP));
    i64::try_from(clipped).map_err(|_| MathError::Overflow)
}

/// Gross leverage limit in bps for a round at return `r`:
///
/// `L = min(2x, floor((0.20 - |r| - 1e-9) / (0.05 * (1 + r))))`, and 0 when `|r| >= 0.20`.
///
/// The extra `1e-9` (one unit of `RET_ONE`) makes the bound strict on the 1e9 grid:
/// after one step at this limit, the exact new return is at most `0.20 - 1e-9`.
pub fn leverage_limit_bps(r: i64) -> Result<u32, MathError> {
    let abs = r.unsigned_abs();
    let cap = RETURN_CAP.unsigned_abs();
    if abs >= cap {
        return Ok(0);
    }
    // abs < cap, so cap - abs - 1 >= 0.
    let room = cap
        .checked_sub(abs)
        .and_then(|x| x.checked_sub(1))
        .ok_or(MathError::Overflow)?;
    let num = u128::from(room)
        .checked_mul(WEIGHT_ONE.unsigned_abs() as u128)
        .and_then(|x| x.checked_mul(RET_ONE.unsigned_abs() as u128))
        .ok_or(MathError::Overflow)?;
    // |r| < 0.20, so 1 + r > 0.8.
    let one_plus_r = RET_ONE.checked_add(r).ok_or(MathError::Overflow)?;
    let one_plus_r = u128::try_from(one_plus_r).map_err(|_| MathError::Overflow)?;
    let den = u128::from(STEP_CLIP.unsigned_abs())
        .checked_mul(one_plus_r)
        .ok_or(MathError::Overflow)?;
    let lim = num.checked_div(den).ok_or(MathError::DivByZero)?;
    let lim = lim.min(u128::from(MAX_LEVERAGE_BPS));
    u32::try_from(lim).map_err(|_| MathError::Overflow)
}

/// Tightest leverage limit over all live rounds on one index:
/// `min(2x, min over rounds of leverage_limit_bps(r_i))`.
/// With no live rounds the result is the 2x cap.
pub fn combined_limit_bps(live_round_returns: &[i64]) -> Result<u32, MathError> {
    let mut lim = MAX_LEVERAGE_BPS;
    for &r in live_round_returns {
        lim = lim.min(leverage_limit_bps(r)?);
    }
    Ok(lim)
}

/// Scales all weights toward zero by the same factor so that `sum |w| <= limit_bps`.
/// Each scaled weight truncates toward zero. Weights already within the limit are unchanged.
pub fn scale_to_limit(w: Weights, limit_bps: u32) -> Result<Weights, MathError> {
    let mut gross: u64 = 0;
    for x in w {
        gross = gross
            .checked_add(u64::from(x.unsigned_abs()))
            .ok_or(MathError::Overflow)?;
    }
    if gross <= u64::from(limit_bps) {
        return Ok(w);
    }
    // gross > limit_bps >= 0, so gross > 0.
    let mut out = [0i32; ASSETS];
    for (o, x) in out.iter_mut().zip(w) {
        let scaled = i128::from(x)
            .checked_mul(i128::from(limit_bps))
            .ok_or(MathError::Overflow)?
            .checked_div(i128::from(gross))
            .ok_or(MathError::DivByZero)?;
        *o = i32::try_from(scaled).map_err(|_| MathError::Overflow)?;
    }
    Ok(out)
}

/// `scale_to_limit(w, leverage_limit_bps(r))`.
pub fn apply_limit(w: Weights, r: i64) -> Result<Weights, MathError> {
    scale_to_limit(w, leverage_limit_bps(r)?)
}

/// `scale_to_limit(w, combined_limit_bps(live_round_returns))`.
pub fn apply_combined_limit(w: Weights, live_round_returns: &[i64]) -> Result<Weights, MathError> {
    scale_to_limit(w, combined_limit_bps(live_round_returns)?)
}

/// `I_next = I + trunc(I * sum(w_i * rho_i) / (1e4 * 1e9))`.
///
/// The change truncates toward zero, so `I_next` always lies between `I` and the exact
/// value. The caller passes limited weights and clipped step returns; this function
/// does not clip. A negative or out-of-range result is `Overflow`.
pub fn step_index(index: u64, w: Weights, rho: [i64; ASSETS]) -> Result<u64, MathError> {
    let mut s: i128 = 0;
    for (wi, ri) in w.into_iter().zip(rho) {
        let term = i128::from(wi)
            .checked_mul(i128::from(ri))
            .ok_or(MathError::Overflow)?;
        s = s.checked_add(term).ok_or(MathError::Overflow)?;
    }
    let delta = i128::from(index)
        .checked_mul(s)
        .ok_or(MathError::Overflow)?
        .checked_div(WEIGHT_ONE_I128 * RET_ONE_I128)
        .ok_or(MathError::DivByZero)?;
    let next = i128::from(index)
        .checked_add(delta)
        .ok_or(MathError::Overflow)?;
    u64::try_from(next).map_err(|_| MathError::Overflow)
}

/// `r = now / start - 1` at 1e9 scale, rounded AWAY from zero.
///
/// Rounding away from zero never understates `|r|`. The leverage limit falls as `|r|`
/// grows, so a limit computed from this `r` is never looser than the exact one.
pub fn round_return(start: u64, now: u64) -> Result<i64, MathError> {
    if start == 0 {
        return Err(MathError::DivByZero);
    }
    let diff = i128::from(now) - i128::from(start);
    let mag = diff
        .unsigned_abs()
        .checked_mul(RET_ONE.unsigned_abs() as u128)
        .ok_or(MathError::Overflow)?;
    let start = u128::from(start);
    let q = mag.checked_div(start).ok_or(MathError::DivByZero)?;
    let q = if mag % start != 0 {
        q.checked_add(1).ok_or(MathError::Overflow)?
    } else {
        q
    };
    let q = i64::try_from(q).map_err(|_| MathError::Overflow)?;
    Ok(if diff < 0 { -q } else { q })
}

/// Payout for matched stake `a` at final round return `r`:
/// Back `floor(a * (1 + 5r))`, Fade `floor(a * (1 - 5r))`, with `r` clamped to
/// `[-0.20, 0.20]` (design I saturates there). Each result is in `[0, 2a]` and
/// `Back + Fade` is `2a` or `2a - 1` (rounding dust stays in the vault).
pub fn payout(stake: u64, side: Side, r: i64) -> Result<u64, MathError> {
    let rc = r.clamp(-RETURN_CAP, RETURN_CAP);
    let signed = match side {
        Side::Back => rc,
        Side::Fade => -rc,
    };
    let mult = PAYOUT_K
        .checked_mul(signed)
        .and_then(|x| x.checked_add(RET_ONE))
        .ok_or(MathError::Overflow)?;
    // mult in [0, 2 * RET_ONE].
    let mult = u128::try_from(mult).map_err(|_| MathError::Overflow)?;
    let out = u128::from(stake)
        .checked_mul(mult)
        .ok_or(MathError::Overflow)?
        .checked_div(RET_ONE.unsigned_abs() as u128)
        .ok_or(MathError::DivByZero)?;
    u64::try_from(out).map_err(|_| MathError::Overflow)
}

/// Matched part of a deposit, by time priority:
/// `clamp(matched_total - offset, 0, amount)`. `offset` is the side total before
/// the deposit. The rest (`amount - matched`) is refunded.
pub fn matched_amount(offset: u64, amount: u64, matched_total: u64) -> u64 {
    // saturating_sub is the clamp at 0 in the formula, not an error path.
    matched_total.saturating_sub(offset).min(amount)
}

/// Equal-weight average of member weight vectors, per asset, truncated toward zero.
/// An empty member list is `DivByZero`.
pub fn basket_weights(members: &[Weights]) -> Result<Weights, MathError> {
    if members.is_empty() {
        return Err(MathError::DivByZero);
    }
    let n = i64::try_from(members.len()).map_err(|_| MathError::Overflow)?;
    let mut out = [0i32; ASSETS];
    for (a, o) in out.iter_mut().enumerate() {
        let mut sum: i64 = 0;
        for m in members {
            sum = sum
                .checked_add(i64::from(m[a]))
                .ok_or(MathError::Overflow)?;
        }
        let avg = sum.checked_div(n).ok_or(MathError::DivByZero)?;
        *o = i32::try_from(avg).map_err(|_| MathError::Overflow)?;
    }
    Ok(out)
}
