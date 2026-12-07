//! Host tests of the Round 3 open-combo rules (no Solana runtime).

use std::collections::BTreeMap;

use anchor_lang::prelude::Pubkey;
use index_math::{
    apply_limit, basket_weights, round_return, step_index, step_return, Weights, ASSETS,
    INDEX_ONE, RETURN_CAP, STEP_SECS,
};
use shadow::combo::{self, FeedInput};
use shadow::constants::{
    COMBO_MAX_LEAD_SECS, EXPIRE_AFTER_SECS, FEED_STEPS, LAG_SECS, MAX_PRICE_AGE_SECS,
    UNIVERSE_MAX,
};
use shadow::error::ShadowError;
use shadow::state::{ComboPosition, ComboRound, Config, Feed, RoundStatus, Side};

const T0: i64 = 1_765_000_020; // step-aligned
const P: u64 = 100 * 100_000_000;
const S: i64 = STEP_SECS;

type UniverseWeights = [[i32; 3]; UNIVERSE_MAX];

fn pk(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}

fn config() -> Config {
    Config {
        admin: pk(1),
        keeper: pk(2),
        usdc_mint: pk(3),
        vault: pk(4),
        paused: false,
        bump: 255,
    }
}

const ADMIN: u8 = 1;
const KEEPER: u8 = 2;

fn universe(n: u8) -> Vec<Pubkey> {
    (0..n).map(|i| pk(100 + i)).collect()
}

fn feed_with_universe(n: u8) -> Feed {
    let mut f = Feed::fresh(0);
    let r = combo::set_universe(&config(), &pk(ADMIN), &mut f, &universe(n));
    assert!(r.is_ok(), "set_universe: {r:?}");
    f
}

fn input(ts: i64, prices: [u64; ASSETS], weights: UniverseWeights) -> FeedInput {
    FeedInput {
        step_ts: ts,
        prices,
        publish_times: [ts; ASSETS],
        weights,
    }
}

fn post(f: &mut Feed, ts: i64, prices: [u64; ASSETS], weights: UniverseWeights) {
    let r = combo::post_feed(&config(), &pk(KEEPER), f, &input(ts, prices, weights), ts);
    assert!(r.is_ok(), "post_feed at {ts}: {r:?}");
}

fn open(f: &mut Feed, members: &[u8], start: i64, dur: u32, now: i64) -> ComboRound {
    match combo::open_combo_round(f, members, start, dur, now, pk(50), 254) {
        Ok(r) => r,
        Err(e) => panic!("open_combo_round: {e:?}"),
    }
}

fn pos(owner: u8, side: Side, amount: u64, offset: u64) -> ComboPosition {
    ComboPosition {
        owner: pk(owner),
        round: pk(9),
        side,
        amount,
        offset,
        claimed: false,
        bump: 0,
    }
}

/// `base * (num/den)^k`, step by step (no overflow).
fn grow(base: u64, num: u64, den: u64, k: i64) -> u64 {
    (0..k).fold(base, |x, _| x * num / den)
}

/// Tiny deterministic generator (xorshift64*).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo + 1) as u64) as i32
    }
}

/// Independent step-by-step replay from a plain map of posted steps
/// (ts -> prices, weights), using only index-math. No ring, no combo code.
fn independent(
    steps: &BTreeMap<i64, ([u64; ASSETS], UniverseWeights)>,
    members: &[u8],
    start: i64,
    end: i64,
) -> (u64, i64, Vec<(i64, u64)>) {
    let mut v = INDEX_ONE;
    let mut trace = Vec::new();
    let mut t = start + S;
    while t <= end {
        let w: Weights = match steps.get(&(t - 2 * S)) {
            Some((_, uw)) => {
                let ms: Vec<Weights> = members.iter().map(|m| uw[*m as usize]).collect();
                basket_weights(&ms).unwrap()
            }
            None => [0; ASSETS],
        };
        let r = round_return(INDEX_ONE, v).unwrap();
        let w = apply_limit(w, r).unwrap();
        let rho = match (steps.get(&(t - S)), steps.get(&t)) {
            (Some((a, _)), Some((b, _))) => {
                let mut x = [0i64; ASSETS];
                for i in 0..ASSETS {
                    x[i] = step_return(a[i], b[i]).unwrap();
                }
                x
            }
            _ => [0; ASSETS],
        };
        v = step_index(v, w, rho).unwrap();
        trace.push((t, v));
        t += S;
    }
    (v, round_return(INDEX_ONE, v).unwrap(), trace)
}

// ---------------------------------------------------------------- feed + universe

#[test]
fn feed_account_fits_cpi_init_limit() {
    let len = 8 + core::mem::size_of::<Feed>();
    assert!(len <= 10_240, "Feed account is {len} bytes");
    assert_eq!(core::mem::size_of::<Feed>() % 8, 0);
    // 20 pubkeys + header + 32 entries of (8 + 24 + 240) bytes.
    assert_eq!(len, 8 + 640 + 8 * 4 + 24 + 32 * 272 + 8);
}

#[test]
fn set_universe_checks_admin_size_and_duplicates() {
    let c = config();
    let mut f = Feed::fresh(0);
    let ten = universe(10);
    assert!(matches!(
        combo::set_universe(&c, &pk(KEEPER), &mut f, &ten),
        Err(ShadowError::NotAdmin)
    ));
    assert!(matches!(
        combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(4)),
        Err(ShadowError::UniverseSize)
    ));
    assert!(matches!(
        combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(21)),
        Err(ShadowError::UniverseSize)
    ));
    let mut dup = universe(6);
    dup[5] = dup[2];
    assert!(matches!(
        combo::set_universe(&c, &pk(ADMIN), &mut f, &dup),
        Err(ShadowError::UniverseSize)
    ));
    let mut zero = universe(6);
    zero[0] = Pubkey::default();
    assert!(matches!(
        combo::set_universe(&c, &pk(ADMIN), &mut f, &zero),
        Err(ShadowError::UniverseSize)
    ));
    assert!(combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(5)).is_ok());
    assert!(combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(20)).is_ok());
    assert_eq!(f.universe(), &universe(20)[..]);
    assert_eq!(f.universe_epoch, 2);
}

#[test]
fn set_universe_rejected_while_a_combo_round_is_open_or_live() {
    let c = config();
    let mut f = feed_with_universe(20);
    let members = [0u8, 1, 2, 3, 4];
    let start = T0 + 5 * S;
    let mut round = open(&mut f, &members, start, 300, T0);
    assert_eq!(f.active_rounds, 1);
    // Open.
    assert!(matches!(
        combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(12)),
        Err(ShadowError::ComboRoundsActive)
    ));
    combo::deposit_combo(&mut round, Side::Back, 10, T0).unwrap();
    combo::deposit_combo(&mut round, Side::Fade, 10, T0).unwrap();
    combo::start_combo_round(&mut f, &mut round, start).unwrap();
    assert_eq!(round.status, RoundStatus::Live);
    // Live.
    assert!(matches!(
        combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(12)),
        Err(ShadowError::ComboRoundsActive)
    ));
    // Feed up to end_ts, then settle frees the universe.
    let mut t = start - 2 * S;
    while t <= round.end_ts {
        post(&mut f, t, [P; 3], [[0; 3]; UNIVERSE_MAX]);
        t += S;
    }
    { let now = round.end_ts; combo::settle_combo_round(&mut f, &mut round, now) }.unwrap();
    assert_eq!(f.active_rounds, 0);
    assert!(combo::set_universe(&c, &pk(ADMIN), &mut f, &universe(12)).is_ok());

    // A refund-only start also frees it.
    let start2 = round.end_ts + 5 * S;
    let mut r2 = open(&mut f, &members, start2, 300, round.end_ts);
    assert_eq!(f.active_rounds, 1);
    combo::start_combo_round(&mut f, &mut r2, start2).unwrap();
    assert!(r2.refund_only);
    assert_eq!(f.active_rounds, 0);
}

#[test]
fn set_universe_clears_the_ring() {
    let mut f = feed_with_universe(10);
    post(&mut f, T0, [P; 3], [[5_000, 0, 0]; UNIVERSE_MAX]);
    assert!(combo::feed_entry_at(&f, T0).is_some());
    combo::set_universe(&config(), &pk(ADMIN), &mut f, &universe(11)).unwrap();
    assert!(combo::feed_entry_at(&f, T0).is_none());
    // post_feed rules still see the last step.
    let r = combo::post_feed(&config(), &pk(KEEPER), &mut f, &input(T0, [P; 3], [[0; 3]; 20]), T0);
    assert!(matches!(r, Err(ShadowError::StepNotAfterLast)));
}

#[test]
fn post_feed_is_keeper_only_and_paused_blocks_it() {
    let mut f = feed_with_universe(10);
    let i = input(T0, [P; 3], [[0; 3]; UNIVERSE_MAX]);
    for who in [ADMIN, 7] {
        assert!(matches!(
            combo::post_feed(&config(), &pk(who), &mut f, &i, T0),
            Err(ShadowError::NotKeeper)
        ));
    }
    let mut c = config();
    c.paused = true;
    assert!(matches!(
        combo::post_feed(&c, &pk(KEEPER), &mut f, &i, T0),
        Err(ShadowError::Paused)
    ));
    assert_eq!(f.last_ts, 0);
    assert!(combo::post_feed(&config(), &pk(KEEPER), &mut f, &i, T0).is_ok());
    assert_eq!(f.last_ts, T0);
}

#[test]
fn post_feed_input_and_price_age_rules() {
    let c = config();
    let k = pk(KEEPER);
    let mut f = feed_with_universe(10);
    let now = T0 + 600;
    let w = [[0; 3]; UNIVERSE_MAX];
    let run = |f: &mut Feed, i: FeedInput| combo::post_feed(&c, &k, f, &i, now);

    assert!(matches!(run(&mut f, input(T0 + 1, [P; 3], w)), Err(ShadowError::NotStepAligned)));
    assert!(matches!(run(&mut f, input(0, [P; 3], w)), Err(ShadowError::NotStepAligned)));
    assert!(matches!(run(&mut f, input(now + S, [P; 3], w)), Err(ShadowError::StepInFuture)));
    assert!(matches!(run(&mut f, input(T0, [P, 0, P], w)), Err(ShadowError::ZeroPrice)));
    let mut i = input(T0, [P; 3], w);
    i.publish_times[2] = now + 1;
    assert!(matches!(run(&mut f, i), Err(ShadowError::PublishTimeInFuture)));
    // Price age: publish_time >= step_ts - 120 s.
    let mut i = input(T0 + 300, [P; 3], w);
    i.publish_times[1] = T0 + 300 - MAX_PRICE_AGE_SECS - 1;
    assert!(matches!(run(&mut f, i), Err(ShadowError::PriceTooOld)));
    i.publish_times[1] = T0 + 300 - MAX_PRICE_AGE_SECS;
    assert!(run(&mut f, i).is_ok());
    // Not after the last step.
    assert!(matches!(run(&mut f, input(T0 + 300, [P; 3], w)), Err(ShadowError::StepNotAfterLast)));
    assert!(matches!(run(&mut f, input(T0 + 240, [P; 3], w)), Err(ShadowError::StepNotAfterLast)));
    // publish_time non-decreasing per asset (asset 1 last published at T0 + 180).
    let mut i = input(T0 + 360, [P; 3], w);
    i.publish_times[1] = T0 + 179;
    assert!(matches!(run(&mut f, i), Err(ShadowError::PublishTimeDecreased)));
    assert_eq!(f.last_ts, T0 + 300);
}

// ---------------------------------------------------------------- open + members

#[test]
fn members_must_be_5_to_10_distinct_sorted_in_universe() {
    let mut f = feed_with_universe(12);
    let start = T0 + 5 * S;
    let bad: [&[u8]; 7] = [
        &[0, 1, 2, 3],                         // 4
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],   // 11
        &[0, 1, 1, 2, 3],                      // duplicate
        &[1, 0, 2, 3, 4],                      // unsorted
        &[0, 1, 2, 3, 12],                     // == universe_len
        &[0, 1, 2, 3, 200],                    // beyond universe
        &[],                                   // empty
    ];
    for m in bad {
        assert!(
            matches!(
                combo::open_combo_round(&mut f, m, start, 300, T0, pk(50), 0),
                Err(ShadowError::ComboMembers)
            ),
            "{m:?}"
        );
    }
    assert_eq!(f.active_rounds, 0);
    let r = open(&mut f, &[0, 1, 2, 3, 11], start, 300, T0);
    assert_eq!(r.members(), &[0, 1, 2, 3, 11]);
    let r = open(&mut f, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], start, 300, T0);
    assert_eq!(r.members_len, 10);
    assert_eq!(r.universe_epoch, f.universe_epoch);
    assert_eq!(f.active_rounds, 2);
}

#[test]
fn open_combo_round_time_rules() {
    let mut f = feed_with_universe(10);
    let m = [0u8, 1, 2, 3, 4];
    let now = T0;
    let o = |f: &mut Feed, start: i64, d: u32| combo::open_combo_round(f, &m, start, d, now, pk(50), 0);
    assert!(matches!(o(&mut f, now + 61, 300), Err(ShadowError::NotStepAligned)));
    assert!(matches!(o(&mut f, now, 300), Err(ShadowError::StartNotInFuture)));
    assert!(matches!(o(&mut f, now - S, 300), Err(ShadowError::StartNotInFuture)));
    for d in [0, 240, 330, 1_260, 86_400] {
        assert!(matches!(o(&mut f, now + S, d), Err(ShadowError::ComboDuration)), "{d}");
    }
    assert!(matches!(
        o(&mut f, now + COMBO_MAX_LEAD_SECS + S, 300),
        Err(ShadowError::ComboStartTooFar)
    ));
    let r = o(&mut f, now + COMBO_MAX_LEAD_SECS, 1_200).unwrap();
    assert_eq!(r.end_ts, now + COMBO_MAX_LEAD_SECS + 1_200);
    let r = o(&mut f, now + S, 300).unwrap();
    assert_eq!((r.start_ts, r.end_ts, r.status), (now + S, now + S + 300, RoundStatus::Open));
}

#[test]
fn deposit_after_start_rejected() {
    let mut f = feed_with_universe(10);
    let start = T0 + 5 * S;
    let mut r = open(&mut f, &[0, 1, 2, 3, 4], start, 300, T0);
    assert_eq!(combo::deposit_combo(&mut r, Side::Back, 7, start - 1).unwrap(), 0);
    assert_eq!(combo::deposit_combo(&mut r, Side::Back, 5, start - 1).unwrap(), 7);
    assert!(matches!(
        combo::deposit_combo(&mut r, Side::Fade, 5, start),
        Err(ShadowError::DepositClosed)
    ));
    assert!(matches!(
        combo::deposit_combo(&mut r, Side::Fade, 0, start - 1),
        Err(ShadowError::ZeroAmount)
    ));
    combo::deposit_combo(&mut r, Side::Fade, 3, start - 1).unwrap();
    assert!(matches!(
        combo::start_combo_round(&mut f, &mut r, start - 1),
        Err(ShadowError::RoundNotStarted)
    ));
    combo::start_combo_round(&mut f, &mut r, start).unwrap();
    assert_eq!(r.matched_total, 3);
    // Live: deposits are closed even with a stale clock.
    assert!(matches!(
        combo::deposit_combo(&mut r, Side::Fade, 5, start - 1),
        Err(ShadowError::WrongRoundStatus)
    ));
}

// ---------------------------------------------------------------- replay

/// Feed with a universe of `n`, posted from `from` to `to` with weights `w(ts)`
/// and prices `p(ts)`; returns the feed and the posted map.
fn build_feed(
    n: u8,
    from: i64,
    to: i64,
    skip: impl Fn(i64) -> bool,
    w: impl Fn(i64) -> UniverseWeights,
    p: impl Fn(i64) -> [u64; ASSETS],
) -> (Feed, BTreeMap<i64, ([u64; ASSETS], UniverseWeights)>) {
    let mut f = feed_with_universe(n);
    let mut map = BTreeMap::new();
    let mut t = from;
    while t <= to {
        if !skip(t) {
            post(&mut f, t, p(t), w(t));
            map.insert(t, (p(t), w(t)));
        }
        t += S;
    }
    (f, map)
}

#[test]
fn replay_equals_independent_calculation_on_random_paths() {
    let mut rng = Rng(0x5eed_c0b0);
    for case in 0..400 {
        let n = 5 + rng.below(16) as u8; // universe 5..=20
        let k = 5 + rng.below(u64::from(n.min(10)) - 4) as usize; // members 5..=min(n,10)
        let mut members: Vec<u8> = (0..n).collect();
        for i in (1..members.len()).rev() {
            let j = rng.below(i as u64 + 1) as usize;
            members.swap(i, j);
        }
        members.truncate(k);
        members.sort_unstable();
        let dur = 300 + 60 * rng.below(16) as u32; // 300..=1200
        let start = T0 + 10 * S;
        let end = start + i64::from(dur);
        // Random path: weights in [-3x, 3x], prices with jumps beyond the 5% clip, skips.
        let mut weights = BTreeMap::new();
        let mut prices = BTreeMap::new();
        let mut px = [P, 900 * P, 30 * P];
        let mut t = T0;
        while t <= end + 5 * S {
            let mut uw = [[0i32; 3]; UNIVERSE_MAX];
            for row in uw.iter_mut().take(n as usize) {
                for x in row.iter_mut() {
                    *x = rng.range_i32(-30_000, 30_000);
                }
            }
            weights.insert(t, uw);
            for x in px.iter_mut() {
                let bp = rng.range_i32(-800, 800) as i64; // up to ±8% per step
                *x = ((*x as i64) + (*x as i64) * bp / 10_000).max(1) as u64;
            }
            prices.insert(t, px);
            t += S;
        }
        let skip_rate = rng.below(4); // 0..=3 in 10
        let skips: Vec<i64> = weights.keys().copied().filter(|_| rng.below(10) < skip_rate).collect();
        let last = end + rng.below(6) as i64 * S;
        let (mut f, map) = build_feed(
            n,
            T0,
            last,
            |t| t != last && skips.contains(&t), // the feed reaches `last`
            |t| weights[&t],
            |t| prices[&t],
        );
        let (want_v, want_r, want_trace) = independent(&map, &members, start, end);
        let mut got_trace = Vec::new();
        let got = combo::replay(&f, &members, start, end, |t, v| got_trace.push((t, v)))
            .unwrap_or_else(|e| panic!("case {case}: replay failed {e:?}"));
        assert_eq!((got.value, got.final_return), (want_v, want_r), "case {case}");
        assert_eq!(got_trace, want_trace, "case {case}");
        assert_eq!(got.steps as usize, want_trace.len());

        // settle_combo_round stores the same result.
        let mut round = open(&mut feed_with_universe(n), &members, start, dur, T0);
        round.back_total = 10;
        round.fade_total = 10;
        round.matched_total = 10;
        round.status = RoundStatus::Live;
        f.active_rounds = 1;
        combo::settle_combo_round(&mut f, &mut round, last).unwrap();
        assert_eq!((round.end_value, round.final_return), (want_v, want_r));
        assert_eq!(round.status, RoundStatus::Settled);
        assert_eq!(f.active_rounds, 0);
    }
}

fn one_member_weights(w: Weights) -> UniverseWeights {
    [w; UNIVERSE_MAX]
}

#[test]
fn weights_apply_two_steps_after_observation() {
    let members = [0u8, 1, 2, 3, 4];
    let start = T0 + 10 * S;
    let end = start + 300;
    // Only the step at `start` observes 1x long SOL. SOL rises 1% every step.
    let (f, _) = build_feed(
        10,
        T0,
        end,
        |_| false,
        |t| if t == start { one_member_weights([10_000, 0, 0]) } else { [[0; 3]; UNIVERSE_MAX] },
        |t| [grow(P, 101, 100, (t - T0) / S), P, P],
    );
    let mut trace = Vec::new();
    let got = combo::replay(&f, &members, start, end, |t, v| trace.push((t, v))).unwrap();
    // Value moves only over (start + 60, start + 120], by the SOL return of that step.
    let p = |t: i64| grow(P, 101, 100, (t - T0) / S);
    let rho = step_return(p(start + S), p(start + 2 * S)).unwrap();
    let want = step_index(INDEX_ONE, [10_000, 0, 0], [rho, 0, 0]).unwrap();
    assert!(want > INDEX_ONE);
    assert_eq!(trace[0], (start + S, INDEX_ONE));
    assert_eq!(trace[1], (start + 2 * S, want));
    assert!(trace[2..].iter().all(|(_, v)| *v == want));
    assert_eq!(got.value, want);
    assert_eq!(LAG_SECS, 2 * S);
}

#[test]
fn gap_gives_zero_rho_and_missing_weights_give_zero_exposure() {
    let members = [0u8, 1, 2, 3, 4];
    let start = T0 + 10 * S;
    let end = start + 600;
    let gap = start + 3 * S;
    let px = |t: i64| [P + (t - T0) as u64 * 1_000_000, P, P]; // SOL up every step
    let (f, map) = build_feed(
        10,
        T0,
        end,
        |t| t == gap,
        |_| one_member_weights([10_000, 0, 0]),
        px,
    );
    let mut trace = Vec::new();
    combo::replay(&f, &members, start, end, |t, v| trace.push((t, v))).unwrap();
    let at = |t: i64| trace.iter().find(|(x, _)| *x == t).map(|(_, v)| *v).unwrap();
    // (gap - 60, gap] and (gap, gap + 60]: a price entry is missing, rho = 0.
    assert_eq!(at(gap), at(gap - S));
    assert_eq!(at(gap + S), at(gap));
    // gap + 120 uses the weights observed at gap: missing, so zero exposure.
    assert_eq!(at(gap + 2 * S), at(gap + S));
    // Every other step moves the value up.
    assert!(at(gap - S) > at(gap - 2 * S));
    assert!(at(gap + 3 * S) > at(gap + 2 * S));
    let (want, _, _) = independent(&map, &members, start, end);
    assert_eq!(trace.last().unwrap().1, want);
}

#[test]
fn per_round_limit_keeps_return_below_cap() {
    let mut rng = Rng(42);
    let mut max_abs = 0i64;
    for case in 0..300 {
        let start = T0 + 10 * S;
        let end = start + 1_200;
        // Even cases: long into a rally. Odd cases: short into it.
        let sign = if case % 2 == 0 { 1 } else { -1 };
        // Members at 4x-10x on every asset, prices moving the clip or more every step.
        let big = rng.range_i32(40_000, 100_000);
        let (f, _) = build_feed(
            20,
            T0,
            end,
            |_| false,
            |_| [[big * sign, big * sign, big * sign]; UNIVERSE_MAX],
            |t| [grow(P, 107, 100, (t - T0) / S); 3],
        );
        let members = [0u8, 3, 7, 11, 15, 19];
        let mut worst = 0i64;
        let got = combo::replay(&f, &members, start, end, |_, v| {
            let r = round_return(INDEX_ONE, v).unwrap();
            worst = worst.max(r.abs());
        })
        .unwrap();
        assert!(got.final_return.abs() < RETURN_CAP, "case {case}: {}", got.final_return);
        assert!(worst < RETURN_CAP, "case {case}: {worst}");
        max_abs = max_abs.max(worst);
    }
    // The paths do push against the cap (the limit binds).
    assert!(max_abs > RETURN_CAP * 9 / 10, "max |r| {max_abs}");
}

#[test]
fn round_return_is_per_round_not_shared() {
    // Two rounds on the same feed, one starting later: each starts at INDEX_ONE.
    let start1 = T0 + 10 * S;
    let start2 = start1 + 5 * S;
    let end = start2 + 300;
    let (f, map) = build_feed(
        10,
        T0,
        end,
        |_| false,
        |_| one_member_weights([20_000, 0, 0]),
        |t| [P + (t - T0) as u64 * 50_000_000, P, P],
    );
    let m = [0u8, 1, 2, 3, 4];
    let a = combo::replay(&f, &m, start1, start2, |_, _| {}).unwrap();
    let b = combo::replay(&f, &m, start2, end, |_, _| {}).unwrap();
    assert_eq!(a.value, independent(&map, &m, start1, start2).0);
    assert_eq!(b.value, independent(&map, &m, start2, end).0);
}

// ---------------------------------------------------------------- settle, expire, claim

#[test]
fn settle_needs_the_feed_at_end_ts() {
    let m = [0u8, 1, 2, 3, 4];
    let start = T0 + 10 * S;
    let mut f = feed_with_universe(10);
    let mut r = open(&mut f, &m, start, 300, T0);
    combo::deposit_combo(&mut r, Side::Back, 5, T0).unwrap();
    combo::deposit_combo(&mut r, Side::Fade, 5, T0).unwrap();
    assert!(matches!(
        { let now = r.end_ts; combo::settle_combo_round(&mut f, &mut r, now) },
        Err(ShadowError::WrongRoundStatus)
    ));
    let mut t = T0;
    while t < r.end_ts {
        post(&mut f, t, [P; 3], [[0; 3]; UNIVERSE_MAX]);
        t += S;
    }
    combo::start_combo_round(&mut f, &mut r, start).unwrap();
    assert!(matches!(
        { let now = r.end_ts + 30; combo::settle_combo_round(&mut f, &mut r, now) },
        Err(ShadowError::FeedNotReached)
    ));
    // Settleable once the feed reaches end_ts, so expiry is refused.
    post(&mut f, r.end_ts, [P; 3], [[0; 3]; UNIVERSE_MAX]);
    assert!(matches!(
        { let now = r.end_ts + EXPIRE_AFTER_SECS + 1; combo::expire_combo_round(&mut f, &mut r, now) },
        Err(ShadowError::ComboCanSettle)
    ));
    { let now = r.end_ts; combo::settle_combo_round(&mut f, &mut r, now) }.unwrap();
    assert_eq!((r.status, r.end_value, r.final_return), (RoundStatus::Settled, INDEX_ONE, 0));
    assert!(matches!(
        { let now = r.end_ts; combo::settle_combo_round(&mut f, &mut r, now) },
        Err(ShadowError::WrongRoundStatus)
    ));
}

#[test]
fn settle_fails_cleanly_when_ring_passed_then_expire_refunds_fully() {
    let m = [0u8, 1, 2, 3, 4];
    let start = T0 + 10 * S;
    let mut f = feed_with_universe(10);
    let mut r = open(&mut f, &m, start, 1_200, T0);
    combo::deposit_combo(&mut r, Side::Back, 70, T0).unwrap();
    combo::deposit_combo(&mut r, Side::Fade, 30, T0).unwrap();
    combo::deposit_combo(&mut r, Side::Fade, 50, T0).unwrap();
    let mut t = T0;
    // Ring holds (last - 32 steps, last]. start - 2 steps leaves it once last >= start + 30 steps.
    let passed_at = start - 2 * S + FEED_STEPS as i64 * S;
    while t < passed_at {
        post(&mut f, t, [P; 3], [[10_000, 0, 0]; UNIVERSE_MAX]);
        t += S;
    }
    combo::start_combo_round(&mut f, &mut r, start).unwrap();
    // Still settleable one step before the ring passes.
    assert!(matches!(
        combo::expire_combo_round(&mut f, &mut r, t),
        Err(ShadowError::ComboCanSettle)
    ));
    post(&mut f, passed_at, [P; 3], [[0; 3]; UNIVERSE_MAX]);
    let before = (r.status, r.end_value, r.final_return, f.active_rounds);
    assert!(matches!(
        combo::settle_combo_round(&mut f, &mut r, passed_at),
        Err(ShadowError::FeedRingPassed)
    ));
    assert_eq!((r.status, r.end_value, r.final_return, f.active_rounds), before);
    combo::expire_combo_round(&mut f, &mut r, passed_at).unwrap();
    assert!(r.refund_only);
    assert_eq!(r.status, RoundStatus::Settled);
    assert_eq!(f.active_rounds, 0);
    let mut ps = [pos(1, Side::Back, 70, 0), pos(2, Side::Fade, 30, 0), pos(3, Side::Fade, 50, 30)];
    let paid: Vec<u64> = ps.iter_mut().map(|p| combo::claim_combo(&mut r, p).unwrap()).collect();
    assert_eq!(paid, vec![70, 30, 50]);
    assert_eq!(r.paid_out, 150);
}

#[test]
fn expire_after_24h_when_feed_stops_before_end() {
    let m = [0u8, 1, 2, 3, 4];
    let start = T0 + 10 * S;
    let mut f = feed_with_universe(10);
    let mut r = open(&mut f, &m, start, 300, T0);
    combo::deposit_combo(&mut r, Side::Back, 5, T0).unwrap();
    combo::deposit_combo(&mut r, Side::Fade, 5, T0).unwrap();
    post(&mut f, start, [P; 3], [[0; 3]; UNIVERSE_MAX]);
    combo::start_combo_round(&mut f, &mut r, start).unwrap();
    // Keeper stops. Not yet 24 h after end_ts.
    let deadline = r.end_ts + EXPIRE_AFTER_SECS;
    assert!(matches!(
        combo::expire_combo_round(&mut f, &mut r, deadline - 1),
        Err(ShadowError::ExpiryNotReached)
    ));
    combo::expire_combo_round(&mut f, &mut r, deadline).unwrap();
    assert!(r.refund_only);
    assert!(matches!(
        combo::expire_combo_round(&mut f, &mut r, deadline),
        Err(ShadowError::WrongRoundStatus)
    ));
    // An Open round that nobody started expires the same way.
    let mut f = feed_with_universe(10);
    let mut r = open(&mut f, &m, start, 300, T0);
    { let now = r.end_ts + EXPIRE_AFTER_SECS; combo::expire_combo_round(&mut f, &mut r, now) }.unwrap();
    assert_eq!(f.active_rounds, 0);
}

#[test]
fn claims_pay_matched_payout_plus_refund_and_only_once() {
    let m = [0u8, 1, 2, 3, 4];
    let start = T0 + 10 * S;
    // Members 1x long SOL; SOL +1% per step.
    let (mut f, _) = build_feed(
        10,
        T0,
        start,
        |_| false,
        |_| one_member_weights([10_000, 0, 0]),
        |t| [P + (t - T0) as u64 * 1_000_000, P, P],
    );
    let mut r = open(&mut f, &m, start + 5 * S, 300, start);
    let b = combo::deposit_combo(&mut r, Side::Back, 100, start).unwrap();
    let f1 = combo::deposit_combo(&mut r, Side::Fade, 60, start).unwrap();
    let f2 = combo::deposit_combo(&mut r, Side::Fade, 60, start).unwrap();
    let mut t = start + S;
    while t <= r.end_ts {
        post(&mut f, t, [P + (t - T0) as u64 * 1_000_000, P, P], one_member_weights([10_000, 0, 0]));
        t += S;
    }
    { let now = r.start_ts; combo::start_combo_round(&mut f, &mut r, now) }.unwrap();
    assert_eq!(r.matched_total, 100);
    { let now = r.end_ts; combo::settle_combo_round(&mut f, &mut r, now) }.unwrap();
    assert!(r.final_return > 0);
    let mut pb = pos(1, Side::Back, 100, b);
    let mut pf1 = pos(2, Side::Fade, 60, f1);
    let mut pf2 = pos(3, Side::Fade, 60, f2);
    let want_b = index_math::payout(100, index_math::Side::Back, r.final_return).unwrap();
    let want_f1 = index_math::payout(60, index_math::Side::Fade, r.final_return).unwrap();
    let want_f2 = index_math::payout(40, index_math::Side::Fade, r.final_return).unwrap() + 20;
    assert_eq!(combo::claim_combo(&mut r, &mut pb).unwrap(), want_b);
    assert_eq!(combo::claim_combo(&mut r, &mut pf1).unwrap(), want_f1);
    assert_eq!(combo::claim_combo(&mut r, &mut pf2).unwrap(), want_f2);
    assert!(matches!(combo::claim_combo(&mut r, &mut pb), Err(ShadowError::AlreadyClaimed)));
    assert!(r.paid_out <= 220);
}

#[test]
fn claim_before_settle_rejected_and_guard_catches_overpay() {
    let mut f = feed_with_universe(10);
    let mut r = open(&mut f, &[0, 1, 2, 3, 4], T0 + S, 300, T0);
    combo::deposit_combo(&mut r, Side::Back, 10, T0).unwrap();
    let mut p = pos(1, Side::Back, 10, 0);
    assert!(matches!(combo::claim_combo(&mut r, &mut p), Err(ShadowError::WrongRoundStatus)));
    // A forged position larger than the deposits is refused.
    r.status = RoundStatus::Settled;
    r.refund_only = true;
    let mut forged = pos(2, Side::Back, 11, 0);
    assert!(matches!(
        combo::claim_combo(&mut r, &mut forged),
        Err(ShadowError::PayoutExceedsDeposits)
    ));
    assert!(!forged.claimed);
}

#[test]
fn claims_conserve_deposits_on_random_rounds() {
    let mut rng = Rng(0xc0ffee);
    for case in 0..1_000 {
        let start = T0 + 10 * S;
        let dur = 300 + 60 * rng.below(16) as u32;
        let wv: Vec<UniverseWeights> = (0..40)
            .map(|_| {
                let mut uw = [[0i32; 3]; UNIVERSE_MAX];
                for row in uw.iter_mut() {
                    for x in row.iter_mut() {
                        *x = rng.range_i32(-50_000, 50_000);
                    }
                }
                uw
            })
            .collect();
        let pv: Vec<[u64; 3]> = (0..40)
            .map(|_| [P + rng.below(P / 5), P + rng.below(P / 5), P + rng.below(P / 5)])
            .collect();
        let idx = |t: i64| ((t - T0) / S) as usize;
        let mut f = feed_with_universe(20);
        let mut r = open(&mut f, &[1, 4, 9, 13, 17, 19], start, dur, T0);
        let mut ps = Vec::new();
        for i in 0..(1 + rng.below(8)) {
            let side = if rng.below(2) == 0 { Side::Back } else { Side::Fade };
            let amt = 1 + rng.below(1_000_000_000);
            let off = combo::deposit_combo(&mut r, side, amt, T0).unwrap();
            ps.push(pos(i as u8, side, amt, off));
        }
        let mut t = T0;
        while t <= r.end_ts {
            if rng.below(10) != 0 || t == r.end_ts {
                post(&mut f, t, pv[idx(t)], wv[idx(t)]);
            }
            t += S;
        }
        combo::start_combo_round(&mut f, &mut r, start).unwrap();
        if r.status == RoundStatus::Live {
            { let now = r.end_ts; combo::settle_combo_round(&mut f, &mut r, now) }.unwrap();
        }
        let mut paid = 0u64;
        for p in ps.iter_mut() {
            paid += combo::claim_combo(&mut r, p).unwrap();
        }
        let deposits = r.back_total + r.fade_total;
        assert!(paid <= deposits, "case {case}: paid {paid} > deposits {deposits}");
        assert_eq!(paid, r.paid_out);
        // Matched dust only: at most 1 base unit per position is lost to rounding.
        assert!(deposits - paid <= ps.len() as u64, "case {case}");
        assert_eq!(f.active_rounds, 0);
    }
}
