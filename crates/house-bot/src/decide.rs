//! Pure decision logic for the house bot. No I/O, no clock, no RPC.
//!
//! Program facts these rules rely on (programs/shadow), for index rounds
//! (`deposit`) and combo rounds (`deposit_combo`) alike:
//! - The position is created with `init`, seeds `[position | combo_position,
//!   round, owner, side]`. So a wallet has at most one position per side per
//!   round and cannot top up.
//! - A deposit fails once `now >= start_ts` (chain clock), with `DepositClosed`.
//! - Matching: `matched_total = min(back_total, fade_total)`, so a deposit of
//!   `gap = |back - fade|` on the smaller side makes the round fully matched.

use std::collections::HashMap;

use shadow_client::{Pubkey, Side};

/// Deposit only when at most this many seconds remain before `start_ts`.
pub const WINDOW_OPEN_SECS: i64 = 60;
/// Deposit only when at least this many seconds remain (margin for confirmation).
pub const WINDOW_CLOSE_SECS: i64 = 10;
/// Failed deposit sends per round, then the round is skipped (ERROR line).
pub const MAX_ROUND_ATTEMPTS: u32 = 3;
/// Failed claim attempts per position, then the position is skipped (ERROR line).
pub const MAX_CLAIM_ATTEMPTS: u32 = 3;

/// Size limits, in USDC base units (1e6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// Most the house deposits into one round.
    pub per_round: u64,
    /// Most the house holds in unclaimed positions across all rounds (both kinds).
    pub total_open: u64,
}

/// Index round (`Round` + `Position`) or combo round (`ComboRound` + `ComboPosition`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundKind {
    Index,
    Combo,
}

impl RoundKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RoundKind::Index => "index",
            RoundKind::Combo => "combo",
        }
    }
}

/// What the bot needs to know about one round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundView {
    pub key: Pubkey,
    pub kind: RoundKind,
    pub start_ts: i64,
    /// Round status is `Open` (deposits still allowed by status).
    pub open: bool,
    pub back_total: u64,
    pub fade_total: u64,
}

/// The house's own positions in one round, as read from chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    pub back: bool,
    pub fade: bool,
}

/// This process's deposit sends in one round.
///
/// - `side` is fixed by the first send. A later retry may only use the same side,
///   so the house never ends up on both sides, even when an earlier send that
///   returned an error lands late.
/// - `amount` is the largest amount sent. It counts as pending exposure until
///   the position shows on chain or the round leaves Open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub side: Side,
    pub amount: u64,
    /// A send returned a signature (confirmed).
    pub landed: bool,
    /// Sends (or pre-send checks) that returned an error.
    pub failures: u32,
}

/// House state for one tick.
#[derive(Debug, Clone, Default)]
pub struct HouseState {
    /// On-chain house positions, by round.
    pub held: HashMap<Pubkey, Held>,
    /// Deposits this process already sent or tried, by round.
    pub sent: HashMap<Pubkey, Attempt>,
    /// Sum of the amounts of unclaimed house positions, all rounds, both kinds.
    pub open_exposure: u64,
    /// House test-USDC token balance.
    pub usdc_balance: u64,
    /// Config.paused: the program rejects deposits.
    pub paused: bool,
}

/// Which limit set the deposit amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    Gap,
    PerRound,
    TotalOpen,
    Balance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    NotOpen,
    /// The house already holds a position in this round. Depositing again would
    /// be a top-up (the program refuses) or the other side (the house never does).
    HasPosition { side: Side },
    /// This process already sent a deposit for this round and it confirmed.
    AlreadySent { side: Side },
    /// `MAX_ROUND_ATTEMPTS` sends failed in this round. The bot leaves it.
    GaveUp { side: Side, failures: u32 },
    /// An earlier send for this round used the other side. It may still land,
    /// so the house does not switch sides.
    CommittedOtherSide { committed: Side },
    TooEarly { secs_left: i64 },
    TooLate { secs_left: i64 },
    Paused,
    Balanced,
    TotalCapReached { open_exposure: u64, cap: u64 },
    NoBalance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Deposit { side: Side, amount: u64, gap: u64, bound: Bound },
    Skip(Skip),
}

/// The smaller side and the gap. `None` when the totals are equal.
pub fn smaller_side(back_total: u64, fade_total: u64) -> Option<(Side, u64)> {
    match back_total.cmp(&fade_total) {
        core::cmp::Ordering::Less => Some((Side::Back, fade_total - back_total)),
        core::cmp::Ordering::Greater => Some((Side::Fade, back_total - fade_total)),
        core::cmp::Ordering::Equal => None,
    }
}

/// `Ok` when `close <= secs_left <= open`.
pub fn check_window(secs_left: i64) -> Result<(), Skip> {
    if secs_left > WINDOW_OPEN_SECS {
        Err(Skip::TooEarly { secs_left })
    } else if secs_left < WINDOW_CLOSE_SECS {
        Err(Skip::TooLate { secs_left })
    } else {
        Ok(())
    }
}

/// Decision for one round. `held` and `attempt` are for this round only.
#[allow(clippy::too_many_arguments)]
pub fn decide(
    round: &RoundView,
    held: Held,
    attempt: Option<Attempt>,
    open_exposure: u64,
    usdc_balance: u64,
    paused: bool,
    caps: Caps,
    now: i64,
) -> Decision {
    if !round.open {
        return Decision::Skip(Skip::NotOpen);
    }
    // One position per wallet per round: no top-up, never the other side.
    if held.back {
        return Decision::Skip(Skip::HasPosition { side: Side::Back });
    }
    if held.fade {
        return Decision::Skip(Skip::HasPosition { side: Side::Fade });
    }
    if let Some(a) = attempt {
        if a.landed {
            return Decision::Skip(Skip::AlreadySent { side: a.side });
        }
        if a.failures >= MAX_ROUND_ATTEMPTS {
            return Decision::Skip(Skip::GaveUp { side: a.side, failures: a.failures });
        }
    }
    if let Err(skip) = check_window(round.start_ts.saturating_sub(now)) {
        return Decision::Skip(skip);
    }
    if paused {
        return Decision::Skip(Skip::Paused);
    }
    let Some((side, gap)) = smaller_side(round.back_total, round.fade_total) else {
        return Decision::Skip(Skip::Balanced);
    };
    if let Some(a) = attempt {
        if a.side != side {
            return Decision::Skip(Skip::CommittedOtherSide { committed: a.side });
        }
    }
    let room = caps.total_open.saturating_sub(open_exposure);
    if room == 0 {
        return Decision::Skip(Skip::TotalCapReached { open_exposure, cap: caps.total_open });
    }
    if usdc_balance == 0 {
        return Decision::Skip(Skip::NoBalance);
    }
    // The smallest limit wins; on a tie the earlier one in this list is reported.
    let (amount, bound) = [
        (gap, Bound::Gap),
        (caps.per_round, Bound::PerRound),
        (room, Bound::TotalOpen),
        (usdc_balance, Bound::Balance),
    ]
    .into_iter()
    .fold((u64::MAX, Bound::Gap), |best, cur| if cur.0 < best.0 { cur } else { best });
    Decision::Deposit { side, amount, gap, bound }
}

/// Exposure the caps use: on-chain unclaimed positions plus every deposit this
/// process sent or tried whose position is not visible yet (it may have landed,
/// or may land late). Saturates: a saturated sum only stops deposits.
pub fn exposure_with_pending(house: &HouseState) -> u64 {
    house
        .sent
        .iter()
        .filter(|(round, _)| {
            let h = house.held.get(round).copied().unwrap_or_default();
            !h.back && !h.fade
        })
        .fold(house.open_exposure, |sum, (_, a)| sum.saturating_add(a.amount))
}

/// Decisions for every round in one tick (index and combo together), earliest
/// start first. Each planned deposit counts against exposure and balance for
/// the rounds after it.
pub fn plan_tick(rounds: &[RoundView], house: &HouseState, caps: Caps, now: i64) -> Vec<(RoundView, Decision)> {
    let mut sorted: Vec<RoundView> = rounds.to_vec();
    sorted.sort_by_key(|r| (r.start_ts, r.key));
    let mut exposure = exposure_with_pending(house);
    let mut balance = house.usdc_balance;
    let mut out = Vec::with_capacity(sorted.len());
    for r in sorted {
        let held = house.held.get(&r.key).copied().unwrap_or_default();
        let attempt = house.sent.get(&r.key).copied();
        // A retry replaces the earlier send (same PDA): do not count both.
        let base = match attempt {
            Some(a) if !a.landed => exposure.saturating_sub(a.amount),
            _ => exposure,
        };
        let d = decide(&r, held, attempt, base, balance, house.paused, caps, now);
        if let Decision::Deposit { amount, .. } = d {
            // amount <= total_open - base and amount <= balance (decide), so no wrap.
            exposure = base.saturating_add(amount);
            balance = balance.saturating_sub(amount);
        }
        out.push((r, d));
    }
    out
}

/// Sum of unclaimed position amounts. `None` on overflow.
pub fn open_exposure(positions: impl IntoIterator<Item = (u64, bool)>) -> Option<u64> {
    positions
        .into_iter()
        .filter(|(_, claimed)| !claimed)
        .try_fold(0u64, |sum, (amount, _)| sum.checked_add(amount))
}

/// A house position is claimed once its round is Settled and it is not claimed yet.
pub fn should_claim(claimed: bool, round_settled: bool) -> bool {
    round_settled && !claimed
}

/// A claim is tried again only while its failures are under the bound.
pub fn claim_allowed(failures: u32) -> bool {
    failures < MAX_CLAIM_ATTEMPTS
}

#[cfg(test)]
mod tests {
    use super::*;

    const U: u64 = 1_000_000;
    const CAPS: Caps = Caps { per_round: 200 * U, total_open: 1_000 * U };
    const START: i64 = 1_000_000;
    const NOW_IN_WINDOW: i64 = START - 30;

    fn round(back: u64, fade: u64) -> RoundView {
        RoundView {
            key: Pubkey::new_unique(),
            kind: RoundKind::Index,
            start_ts: START,
            open: true,
            back_total: back,
            fade_total: fade,
        }
    }

    fn combo(back: u64, fade: u64) -> RoundView {
        RoundView { kind: RoundKind::Combo, ..round(back, fade) }
    }

    fn landed(side: Side, amount: u64) -> Attempt {
        Attempt { side, amount, landed: true, failures: 0 }
    }

    fn failed(side: Side, amount: u64, failures: u32) -> Attempt {
        Attempt { side, amount, landed: false, failures }
    }

    fn d(r: &RoundView, now: i64) -> Decision {
        decide(r, Held::default(), None, 0, 10_000 * U, false, CAPS, now)
    }

    // ---- imbalance

    #[test]
    fn lone_back_bet_is_matched_by_fade() {
        let r = round(50 * U, 0);
        assert_eq!(
            d(&r, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Fade, amount: 50 * U, gap: 50 * U, bound: Bound::Gap }
        );
    }

    #[test]
    fn fade_heavy_round_is_matched_by_back() {
        let r = round(10 * U, 80 * U);
        assert_eq!(
            d(&r, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Back, amount: 70 * U, gap: 70 * U, bound: Bound::Gap }
        );
    }

    #[test]
    fn balanced_or_empty_round_is_skipped() {
        assert_eq!(d(&round(40 * U, 40 * U), NOW_IN_WINDOW), Decision::Skip(Skip::Balanced));
        assert_eq!(d(&round(0, 0), NOW_IN_WINDOW), Decision::Skip(Skip::Balanced));
    }

    #[test]
    fn smaller_side_and_gap() {
        assert_eq!(smaller_side(5, 3), Some((Side::Fade, 2)));
        assert_eq!(smaller_side(3, 5), Some((Side::Back, 2)));
        assert_eq!(smaller_side(7, 7), None);
        assert_eq!(smaller_side(u64::MAX, 0), Some((Side::Fade, u64::MAX)));
    }

    #[test]
    fn deposit_fully_matches_the_round_when_uncapped() {
        // After the deposit, min(back, fade) == max(back, fade).
        for (b, f) in [(1, 0), (0, 9), (123 * U, 7 * U), (3, 199 * U)] {
            let r = round(b, f);
            match d(&r, NOW_IN_WINDOW) {
                Decision::Deposit { side: Side::Back, amount, .. } => assert_eq!(b + amount, f),
                Decision::Deposit { side: Side::Fade, amount, .. } => assert_eq!(f + amount, b),
                other => panic!("expected deposit for ({b},{f}), got {other:?}"),
            }
        }
    }

    // ---- caps

    #[test]
    fn per_round_cap_limits_a_large_gap() {
        let r = round(500 * U, 0);
        assert_eq!(
            d(&r, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Fade, amount: 200 * U, gap: 500 * U, bound: Bound::PerRound }
        );
    }

    #[test]
    fn total_open_cap_limits_and_then_stops() {
        let r = round(150 * U, 0);
        assert_eq!(
            decide(&r, Held::default(), None, 900 * U, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Fade, amount: 100 * U, gap: 150 * U, bound: Bound::TotalOpen }
        );
        assert_eq!(
            decide(&r, Held::default(), None, 1_000 * U, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::TotalCapReached { open_exposure: 1_000 * U, cap: 1_000 * U })
        );
        // Exposure above the cap (cap lowered on restart) also stops, no underflow.
        assert_eq!(
            decide(&r, Held::default(), None, 1_500 * U, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::TotalCapReached { open_exposure: 1_500 * U, cap: 1_000 * U })
        );
    }

    #[test]
    fn balance_limits_and_empty_wallet_skips() {
        let r = round(150 * U, 0);
        assert_eq!(
            decide(&r, Held::default(), None, 0, 30 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Fade, amount: 30 * U, gap: 150 * U, bound: Bound::Balance }
        );
        assert_eq!(
            decide(&r, Held::default(), None, 0, 0, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::NoBalance)
        );
    }

    #[test]
    fn a_tie_reports_the_earlier_limit() {
        // gap == per-round cap: Gap is reported (the round becomes fully matched).
        assert_eq!(
            d(&round(200 * U, 0), NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Fade, amount: 200 * U, gap: 200 * U, bound: Bound::Gap }
        );
    }

    #[test]
    fn amount_never_exceeds_any_limit() {
        for gap in [1, 50 * U, 199 * U, 200 * U, 201 * U, 5_000 * U] {
            for exposure in [0, 500 * U, 950 * U, 999 * U] {
                for balance in [1, 20 * U, 10_000 * U] {
                    let r = round(gap, 0);
                    if let Decision::Deposit { amount, .. } =
                        decide(&r, Held::default(), None, exposure, balance, false, CAPS, NOW_IN_WINDOW)
                    {
                        assert!(amount > 0);
                        assert!(amount <= gap);
                        assert!(amount <= CAPS.per_round);
                        assert!(exposure + amount <= CAPS.total_open);
                        assert!(amount <= balance);
                    }
                }
            }
        }
    }

    // ---- timing window

    #[test]
    fn timing_window_edges() {
        let r = round(50 * U, 0);
        assert_eq!(d(&r, START - 61), Decision::Skip(Skip::TooEarly { secs_left: 61 }));
        assert!(matches!(d(&r, START - 60), Decision::Deposit { .. }));
        assert!(matches!(d(&r, START - 10), Decision::Deposit { .. }));
        assert_eq!(d(&r, START - 9), Decision::Skip(Skip::TooLate { secs_left: 9 }));
        assert_eq!(d(&r, START), Decision::Skip(Skip::TooLate { secs_left: 0 }));
        assert_eq!(d(&r, START + 5), Decision::Skip(Skip::TooLate { secs_left: -5 }));
    }

    #[test]
    fn window_is_wider_than_the_slowest_poll() {
        // Poll interval is at most 20 s (config.rs), so at least two polls land in the window.
        let width = WINDOW_OPEN_SECS - WINDOW_CLOSE_SECS;
        assert!(width >= 2 * crate::config::MAX_POLL_SECS as i64);
        assert_eq!(check_window(60), Ok(()));
        assert_eq!(check_window(10), Ok(()));
        assert_eq!(check_window(61), Err(Skip::TooEarly { secs_left: 61 }));
        assert_eq!(check_window(9), Err(Skip::TooLate { secs_left: 9 }));
    }

    // ---- one side only, once per round

    #[test]
    fn never_bets_the_other_side() {
        // House holds Back; Fade is now the smaller side. It must not add Fade.
        let r = round(300 * U, 100 * U);
        let held = Held { back: true, fade: false };
        assert_eq!(
            decide(&r, held, None, 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::HasPosition { side: Side::Back })
        );
    }

    #[test]
    fn never_tops_up_its_own_side() {
        // House holds Fade, which is still the smaller side. The program has no top-ups.
        let r = round(300 * U, 100 * U);
        let held = Held { back: false, fade: true };
        assert_eq!(
            decide(&r, held, None, 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::HasPosition { side: Side::Fade })
        );
    }

    #[test]
    fn a_sent_deposit_blocks_the_round_even_before_chain_shows_it() {
        let r = round(100 * U, 300 * U);
        for sent in [Side::Back, Side::Fade] {
            assert_eq!(
                decide(&r, Held::default(), Some(landed(sent, 5 * U)), 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
                Decision::Skip(Skip::AlreadySent { side: sent })
            );
        }
    }

    // ---- status

    #[test]
    fn not_open_or_paused_is_skipped() {
        let mut r = round(50 * U, 0);
        assert_eq!(
            decide(&r, Held::default(), None, 0, 10_000 * U, true, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::Paused)
        );
        r.open = false;
        assert_eq!(d(&r, NOW_IN_WINDOW), Decision::Skip(Skip::NotOpen));
    }

    // ---- whole tick

    #[test]
    fn plan_tick_spends_caps_across_rounds_in_start_order() {
        let caps = Caps { per_round: 200 * U, total_open: 300 * U };
        let mut late = round(600 * U, 0);
        late.start_ts = START + 20;
        let early = round(0, 600 * U);
        let mut third = round(5 * U, 0);
        third.start_ts = START + 25;
        let house = HouseState { usdc_balance: 10_000 * U, ..HouseState::default() };
        // now = START - 10: 10, 30 and 35 s left, all in the window.
        let plan = plan_tick(&[late, third, early], &house, caps, START - 10);
        let got: Vec<(i64, Decision)> = plan.iter().map(|(r, d)| (r.start_ts, *d)).collect();
        assert_eq!(
            got,
            vec![
                (START, Decision::Deposit { side: Side::Back, amount: 200 * U, gap: 600 * U, bound: Bound::PerRound }),
                (START + 20, Decision::Deposit { side: Side::Fade, amount: 100 * U, gap: 600 * U, bound: Bound::TotalOpen }),
                (START + 25, Decision::Skip(Skip::TotalCapReached { open_exposure: 300 * U, cap: 300 * U })),
            ]
        );
    }

    #[test]
    fn plan_tick_spends_balance_across_rounds() {
        let a = round(100 * U, 0);
        let mut b = round(100 * U, 0);
        b.start_ts = START + 1;
        let house = HouseState { usdc_balance: 150 * U, ..HouseState::default() };
        let plan = plan_tick(&[a, b], &house, CAPS, NOW_IN_WINDOW);
        assert_eq!(plan[0].1, Decision::Deposit { side: Side::Fade, amount: 100 * U, gap: 100 * U, bound: Bound::Gap });
        assert_eq!(plan[1].1, Decision::Deposit { side: Side::Fade, amount: 50 * U, gap: 100 * U, bound: Bound::Balance });
    }

    #[test]
    fn plan_tick_uses_held_and_sent_per_round() {
        let a = round(100 * U, 0);
        let b = round(0, 100 * U);
        let mut house = HouseState { usdc_balance: 10_000 * U, ..HouseState::default() };
        house.held.insert(a.key, Held { back: false, fade: true });
        house.sent.insert(b.key, landed(Side::Back, 100 * U));
        let plan = plan_tick(&[a, b], &house, CAPS, NOW_IN_WINDOW);
        let by_key: HashMap<Pubkey, Decision> = plan.into_iter().map(|(r, d)| (r.key, d)).collect();
        assert_eq!(by_key[&a.key], Decision::Skip(Skip::HasPosition { side: Side::Fade }));
        assert_eq!(by_key[&b.key], Decision::Skip(Skip::AlreadySent { side: Side::Back }));
    }

    // ---- exposure and claims

    #[test]
    fn open_exposure_counts_unclaimed_only() {
        assert_eq!(open_exposure([(5, false), (7, true), (11, false)]), Some(16));
        assert_eq!(open_exposure([]), Some(0));
        assert_eq!(open_exposure([(u64::MAX, false), (1, false)]), None);
    }

    #[test]
    fn claims_only_settled_unclaimed() {
        assert!(should_claim(false, true));
        assert!(!should_claim(true, true));
        assert!(!should_claim(false, false));
        assert!(!should_claim(true, false));
    }
    // ---- combos

    #[test]
    fn combo_rounds_follow_the_same_rules() {
        let r = combo(0, 40 * U);
        assert_eq!(
            d(&r, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Back, amount: 40 * U, gap: 40 * U, bound: Bound::Gap }
        );
        assert_eq!(d(&combo(9 * U, 9 * U), NOW_IN_WINDOW), Decision::Skip(Skip::Balanced));
        assert_eq!(d(&combo(1, 0), START - 61), Decision::Skip(Skip::TooEarly { secs_left: 61 }));
        assert_eq!(d(&combo(1, 0), START - 9), Decision::Skip(Skip::TooLate { secs_left: 9 }));
        let held = Held { back: false, fade: true };
        assert_eq!(
            decide(&combo(300 * U, 0), held, None, 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::HasPosition { side: Side::Fade })
        );
    }

    #[test]
    fn combo_per_round_cap_is_100_by_default() {
        let caps = Caps {
            per_round: crate::config::DEFAULT_MAX_PER_ROUND_USDC * U,
            total_open: crate::config::DEFAULT_MAX_TOTAL_OPEN_USDC * U,
        };
        assert_eq!(caps.per_round, 100 * U);
        assert_eq!(
            decide(&combo(0, 250 * U), Held::default(), None, 0, 10_000 * U, false, caps, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Back, amount: 100 * U, gap: 250 * U, bound: Bound::PerRound }
        );
    }

    #[test]
    fn total_cap_is_shared_by_index_and_combo_rounds() {
        let caps = Caps { per_round: 100 * U, total_open: 1_000 * U };
        // 950 already open (positions of either kind): 50 left for all rounds.
        let a = combo(500 * U, 0);
        let mut b = round(0, 500 * U);
        b.start_ts = START + 1;
        let mut c = combo(0, 500 * U);
        c.start_ts = START + 2;
        let house = HouseState { open_exposure: 950 * U, usdc_balance: 10_000 * U, ..HouseState::default() };
        let plan = plan_tick(&[c, b, a], &house, caps, NOW_IN_WINDOW);
        let got: Vec<Decision> = plan.iter().map(|(_, d)| *d).collect();
        assert_eq!(
            got,
            vec![
                Decision::Deposit { side: Side::Fade, amount: 50 * U, gap: 500 * U, bound: Bound::TotalOpen },
                Decision::Skip(Skip::TotalCapReached { open_exposure: 1_000 * U, cap: 1_000 * U }),
                Decision::Skip(Skip::TotalCapReached { open_exposure: 1_000 * U, cap: 1_000 * U }),
            ]
        );
    }

    #[test]
    fn many_open_combos_never_exceed_the_total_cap() {
        // Anyone can open combo rounds: 30 lone bets must not pull the house past the cap.
        let caps = Caps { per_round: 100 * U, total_open: 1_000 * U };
        let rounds: Vec<RoundView> = (0..30).map(|i| RoundView { start_ts: START + i, ..combo(80 * U, 0) }).collect();
        let house = HouseState { usdc_balance: 100_000 * U, ..HouseState::default() };
        let plan = plan_tick(&rounds, &house, caps, START - 40);
        let total: u64 = plan
            .iter()
            .filter_map(|(_, d)| match d {
                Decision::Deposit { amount, .. } => Some(*amount),
                Decision::Skip(_) => None,
            })
            .sum();
        assert_eq!(total, 1_000 * U);
    }

    // ---- bounded retries (HB-2)

    #[test]
    fn a_failed_send_is_retried_on_the_same_side_only() {
        let r = combo(0, 60 * U);
        // Earlier send on Back failed; Back is still the smaller side: retry.
        assert_eq!(
            decide(&r, Held::default(), Some(failed(Side::Back, 60 * U, 1)), 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Deposit { side: Side::Back, amount: 60 * U, gap: 60 * U, bound: Bound::Gap }
        );
        // The totals moved and Fade is now smaller. The failed Back send may still
        // land, so the house must not switch to Fade.
        let moved = combo(90 * U, 60 * U);
        assert_eq!(
            decide(&moved, Held::default(), Some(failed(Side::Back, 60 * U, 1)), 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::CommittedOtherSide { committed: Side::Back })
        );
    }

    #[test]
    fn a_round_is_skipped_after_the_failure_bound() {
        let r = combo(0, 60 * U);
        let a = failed(Side::Back, 60 * U, MAX_ROUND_ATTEMPTS);
        assert_eq!(
            decide(&r, Held::default(), Some(a), 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Skip(Skip::GaveUp { side: Side::Back, failures: MAX_ROUND_ATTEMPTS })
        );
        let below = failed(Side::Back, 60 * U, MAX_ROUND_ATTEMPTS - 1);
        assert!(matches!(
            decide(&r, Held::default(), Some(below), 0, 10_000 * U, false, CAPS, NOW_IN_WINDOW),
            Decision::Deposit { .. }
        ));
    }

    #[test]
    fn pending_sends_count_against_the_total_cap() {
        let caps = Caps { per_round: 100 * U, total_open: 150 * U };
        let a = combo(0, 100 * U);
        let mut b = combo(100 * U, 0);
        b.start_ts = START + 1;
        let other = Pubkey::new_unique();
        let mut house = HouseState { usdc_balance: 10_000 * U, ..HouseState::default() };
        // A confirmed send in another round, not yet visible on chain: 100 pending.
        house.sent.insert(other, landed(Side::Fade, 100 * U));
        assert_eq!(exposure_with_pending(&house), 100 * U);
        // `a` had a failed 100 send on Back: the retry replaces it, not adds to it.
        house.sent.insert(a.key, failed(Side::Back, 100 * U, 1));
        assert_eq!(exposure_with_pending(&house), 200 * U);
        let plan = plan_tick(&[b, a], &house, caps, NOW_IN_WINDOW);
        assert_eq!(plan[0].1, Decision::Deposit { side: Side::Back, amount: 50 * U, gap: 100 * U, bound: Bound::TotalOpen });
        assert_eq!(plan[1].1, Decision::Skip(Skip::TotalCapReached { open_exposure: 150 * U, cap: 150 * U }));
        // Once the position shows on chain, it is in open_exposure and no longer pending.
        house.held.insert(other, Held { back: false, fade: true });
        assert_eq!(exposure_with_pending(&house), 100 * U);
    }

    #[test]
    fn claims_are_bounded() {
        assert!(claim_allowed(0));
        assert!(claim_allowed(MAX_CLAIM_ATTEMPTS - 1));
        assert!(!claim_allowed(MAX_CLAIM_ATTEMPTS));
    }
}
