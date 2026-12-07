//! Host tests of the business rules (no Solana runtime).

use anchor_lang::prelude::Pubkey;
use index_math::{
    leverage_limit_bps, round_return, scale_to_limit, Weights, ASSETS, INDEX_ONE, RETURN_CAP,
    STEP_SECS,
};
use shadow::constants::{EXPIRE_AFTER_SECS, FAUCET_MAX, MAX_PRICE_AGE_SECS, ROUND_SECS, ROUND_SLOTS};
use shadow::error::ShadowError;
use shadow::rules::{self, StepInput, StepOutcome};
use shadow::state::{Config, IndexAccount, Position, Round, RoundSlot, RoundStatus, Side};

const T0: i64 = 1_765_000_020; // step-aligned: 1_765_000_020 % 60 == 0
const P: u64 = 100 * 100_000_000;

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

fn step(ts: i64, w: Weights, prices: [u64; ASSETS]) -> StepInput {
    StepInput {
        step_ts: ts,
        observed_weights: w,
        prices,
        publish_times: [ts; ASSETS],
    }
}

fn post(ix: &mut IndexAccount, ts: i64, w: Weights, prices: [u64; ASSETS]) -> StepOutcome {
    match rules::post_step(ix, &step(ts, w, prices), ts) {
        Ok(o) => o,
        Err(e) => panic!("post_step at {ts} failed: {e:?}"),
    }
}

fn pos(owner: u8, side: Side, amount: u64, offset: u64) -> Position {
    Position {
        owner: pk(owner),
        round: pk(9),
        side,
        amount,
        offset,
        claimed: false,
        bump: 0,
    }
}

/// Tiny deterministic generator (xorshift64*), so tests need no extra crates.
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
}

#[test]
fn t0_is_step_aligned() {
    assert_eq!(T0 % STEP_SECS, 0);
}

// ---------------------------------------------------------------- access

#[test]
fn non_keeper_post_step_rejected() {
    let c = config();
    assert!(matches!(rules::check_keeper(&c, &pk(7)), Err(ShadowError::NotKeeper)));
    assert!(matches!(rules::check_keeper(&c, &pk(1)), Err(ShadowError::NotKeeper)));
    assert!(rules::check_keeper(&c, &pk(2)).is_ok());
}

#[test]
fn non_admin_rejected() {
    let c = config();
    assert!(matches!(rules::check_admin(&c, &pk(2)), Err(ShadowError::NotAdmin)));
    assert!(rules::check_admin(&c, &pk(1)).is_ok());
}

#[test]
fn pause_blocks() {
    let mut c = config();
    assert!(rules::check_not_paused(&c).is_ok());
    c.paused = true;
    assert!(matches!(rules::check_not_paused(&c), Err(ShadowError::Paused)));
}

#[test]
fn faucet_cap() {
    assert!(rules::check_faucet_amount(FAUCET_MAX).is_ok());
    assert!(rules::check_faucet_amount(1).is_ok());
    assert!(matches!(rules::check_faucet_amount(0), Err(ShadowError::FaucetAmount)));
    assert!(matches!(
        rules::check_faucet_amount(FAUCET_MAX + 1),
        Err(ShadowError::FaucetAmount)
    ));
}

#[test]
fn members_capped() {
    let mut ix = IndexAccount::fresh(1, 0);
    let ten: Vec<Pubkey> = (0..10).map(pk).collect();
    assert!(rules::init_index(&mut ix, &ten).is_ok());
    assert_eq!(ix.members(), &ten[..]);
    let eleven: Vec<Pubkey> = (0..11).map(pk).collect();
    let mut ix = IndexAccount::fresh(1, 0);
    assert!(matches!(rules::init_index(&mut ix, &eleven), Err(ShadowError::TooManyMembers)));
}

// ---------------------------------------------------------------- post_step validation

#[test]
fn post_step_input_checks() {
    let mut ix = IndexAccount::fresh(1, 0);
    let now = T0 + 600;
    let bad = |ix: &mut IndexAccount, s: StepInput| rules::post_step(ix, &s, now);

    assert!(matches!(bad(&mut ix, step(T0 + 1, [0; 3], [P; 3])), Err(ShadowError::NotStepAligned)));
    assert!(matches!(bad(&mut ix, step(0, [0; 3], [P; 3])), Err(ShadowError::NotStepAligned)));
    assert!(matches!(bad(&mut ix, step(now + 60, [0; 3], [P; 3])), Err(ShadowError::StepInFuture)));
    assert!(matches!(bad(&mut ix, step(T0, [0; 3], [P, 0, P])), Err(ShadowError::ZeroPrice)));
    let mut s = step(T0, [0; 3], [P; 3]);
    s.publish_times[1] = now + 1;
    assert!(matches!(bad(&mut ix, s), Err(ShadowError::PublishTimeInFuture)));

    assert!(bad(&mut ix, step(T0, [0; 3], [P; 3])).is_ok());
    // Same ts again, or earlier: rejected.
    assert!(matches!(bad(&mut ix, step(T0, [0; 3], [P; 3])), Err(ShadowError::StepNotAfterLast)));
    assert!(matches!(
        bad(&mut ix, step(T0 - 60, [0; 3], [P; 3])),
        Err(ShadowError::StepNotAfterLast)
    ));
    // publish_time going backwards for one asset: rejected; equal is fine.
    let mut s = step(T0 + 60, [0; 3], [P; 3]);
    s.publish_times = [T0, T0 - 1, T0 + 60];
    assert!(matches!(bad(&mut ix, s), Err(ShadowError::PublishTimeDecreased)));
    s.publish_times = [T0, T0, T0];
    assert!(bad(&mut ix, s).is_ok());
}

/// F1: a price published more than MAX_PRICE_AGE_SECS before step_ts is
/// rejected (the live Pyth shard-0 ETH account was 9.5 h old on Dec 5).
#[test]
fn post_step_rejects_old_prices() {
    let mut ix = IndexAccount::fresh(1, 0);
    let t = T0 + 600;
    let mut s = step(t, [0; 3], [P; 3]);
    s.publish_times[2] = t - MAX_PRICE_AGE_SECS - 1;
    assert!(matches!(rules::post_step(&mut ix, &s, t), Err(ShadowError::PriceTooOld)));
    assert_eq!(ix.last_step_ts, 0, "nothing committed");
    // Exactly at the bound: accepted.
    s.publish_times[2] = t - MAX_PRICE_AGE_SECS;
    assert!(rules::post_step(&mut ix, &s, t).is_ok());
    // A late post (now well after step_ts) still measures age from step_ts.
    let t2 = t + 60;
    let s2 = step(t2, [0; 3], [P; 3]);
    assert!(rules::post_step(&mut ix, &s2, t2 + 3_600).is_ok());
}

// ---------------------------------------------------------------- lag

#[test]
fn lag_applies_weights_two_steps_later() {
    let mut ix = IndexAccount::fresh(1, 0);
    let one_x_sol: Weights = [10_000, 0, 0];
    // Prices: SOL +1% every step.
    let price = |k: u64| -> [u64; 3] { [P + k * P / 100, P, P] };

    let o0 = post(&mut ix, T0, [0; 3], price(0));
    assert!(!o0.contiguous);
    assert_eq!(o0.value, INDEX_ONE);

    // Observed at step 1.
    let o1 = post(&mut ix, T0 + 60, one_x_sol, price(1));
    assert_eq!(o1.lagged, [0; 3]);
    assert_eq!(o1.value, INDEX_ONE);

    // Step 2: still the weights of step 0 (zero).
    let o2 = post(&mut ix, T0 + 120, [0; 3], price(2));
    assert_eq!(o2.lagged, [0; 3]);
    assert_eq!(o2.value, INDEX_ONE);

    // Step 3 = 1 + LAG_STEPS: weights of step 1 apply.
    let o3 = post(&mut ix, T0 + 180, [0; 3], price(3));
    assert!(o3.contiguous);
    assert_eq!(o3.lagged, one_x_sol);
    assert_eq!(o3.applied, one_x_sol);
    let rho = index_math::step_return(price(2)[0], price(3)[0]).unwrap();
    assert_eq!(o3.rho[0], rho);
    let expect = index_math::step_index(INDEX_ONE, one_x_sol, o3.rho).unwrap();
    assert_eq!(o3.value, expect);
    assert!(o3.value > INDEX_ONE);

    // Step 4: weights of step 2 (zero) apply again.
    let o4 = post(&mut ix, T0 + 240, [0; 3], price(4));
    assert_eq!(o4.lagged, [0; 3]);
    assert_eq!(o4.value, o3.value);
    assert_eq!(ix.value_at(T0 + 180), Some(o3.value));
}

// ---------------------------------------------------------------- gap

#[test]
fn gap_gives_zero_rho() {
    let mut ix = IndexAccount::fresh(1, 0);
    let w: Weights = [20_000, 0, 0];
    post(&mut ix, T0, w, [P; 3]);
    post(&mut ix, T0 + 60, w, [P; 3]);
    let o2 = post(&mut ix, T0 + 120, w, [P; 3]);
    assert_eq!(o2.applied, w);
    let before = ix.value;

    // Skip two steps; SOL jumps 4% over the gap.
    let o_gap = post(&mut ix, T0 + 300, w, [P + 4 * P / 100, P, P]);
    assert!(!o_gap.contiguous);
    assert_eq!(o_gap.rho, [0; 3]);
    assert_eq!(o_gap.applied, [0; 3]);
    assert_eq!(o_gap.value, before);

    // Next step: weights observed at T0+240 (never posted) -> zero exposure.
    let o_next = post(&mut ix, T0 + 360, w, [P + 5 * P / 100, P, P]);
    assert!(o_next.contiguous);
    assert_eq!(o_next.lagged, [0; 3]);
    assert_eq!(o_next.value, before);
    assert_ne!(o_next.rho, [0; 3]);

    // Two steps after the gap: weights observed at T0+300 apply.
    let o_after = post(&mut ix, T0 + 420, w, [P; 3]);
    assert_eq!(o_after.lagged, w);
    assert!(o_after.value < before);
}

// ---------------------------------------------------------------- live-round limit

fn slot(start_ts: i64, start_value: u64, has_start: u8) -> RoundSlot {
    RoundSlot {
        start_ts,
        end_ts: start_ts + ROUND_SECS,
        start_value,
        end_value: 0,
        used: 1,
        has_start,
        has_end: 0,
        _pad: [0; 5],
    }
}

#[test]
fn live_round_limit_used() {
    let mut ix = IndexAccount::fresh(1, 0);
    let w: Weights = [20_000, -10_000, 5_000]; // gross 3.5x
    post(&mut ix, T0, w, [P; 3]);
    post(&mut ix, T0 + 60, w, [P; 3]);
    // Round A: r = +15% at the current value; round B: r = -5%.
    let v = ix.value;
    let start_a = v * 100 / 115;
    let start_b = v * 100 / 95;
    ix.rounds[0] = slot(T0 - 3_600, start_a, 1);
    ix.rounds[1] = slot(T0 - 7_200, start_b, 1);
    // Not started yet: must not count.
    ix.rounds[2] = slot(T0 + 3_600, 1, 0);
    // Ended before this move: must not count, even with a huge return.
    let mut ended = slot(T0 - ROUND_SECS - 600, v * 100 / 119, 1);
    ended.end_ts = T0;
    ix.rounds[3] = ended;

    let r_a = round_return(start_a, v).unwrap();
    let r_b = round_return(start_b, v).unwrap();
    let expect_lim = leverage_limit_bps(r_a).unwrap().min(leverage_limit_bps(r_b).unwrap());
    assert!(expect_lim < 20_000, "test must bind the limit: {expect_lim}");

    let o = post(&mut ix, T0 + 120, [0; 3], [P + P / 100, P, P]);
    assert_eq!(o.lagged, w);
    assert_eq!(o.limit_bps, expect_lim);
    assert_eq!(o.applied, scale_to_limit(w, expect_lim).unwrap());
    let gross: u32 = o.applied.iter().map(|x| x.unsigned_abs()).sum();
    assert!(gross <= expect_lim);
}

#[test]
fn no_live_rounds_cap_is_two_x() {
    let mut ix = IndexAccount::fresh(1, 0);
    let w: Weights = [30_000, 0, 0];
    post(&mut ix, T0, w, [P; 3]);
    post(&mut ix, T0 + 60, w, [P; 3]);
    let o = post(&mut ix, T0 + 120, w, [P; 3]);
    assert_eq!(o.limit_bps, 20_000);
    assert_eq!(o.applied, [20_000, 0, 0]);
}

#[test]
fn adversarial_steps_keep_live_rounds_below_cap() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 120;
    rules::register_round(&mut ix, start, T0 - 1).unwrap();
    let mut rng = Rng(7);
    let mut prices = [P; 3];
    let mut ts = T0;
    let mut max_r = 0i64;
    // 1_000 steps stay inside the 24 h round. Weights flip sign every step and
    // prices move 5-6% the same way, so with the 2-step lag every applied step earns.
    for k in 0..1_000u64 {
        let up = k % 2 == 0;
        let w: Weights = if up { [20_000; 3] } else { [-20_000; 3] };
        for p in prices.iter_mut() {
            let mv = *p / 20 + rng.below(2) * (*p / 100);
            *p = if up { *p + mv } else { *p - mv };
        }
        post(&mut ix, ts, w, prices);
        if let Some(s) = ix.rounds.iter().find(|s| s.used == 1 && s.has_start == 1) {
            let r = round_return(s.start_value, ix.value).unwrap();
            assert!(r.abs() < RETURN_CAP, "|r| reached the cap: {r}");
            max_r = max_r.max(r.abs());
        }
        ts += 60;
    }
    assert!(max_r > RETURN_CAP * 99 / 100, "adversary too weak: {max_r}");
}

// ---------------------------------------------------------------- rounds

#[test]
fn register_round_checks() {
    let mut ix = IndexAccount::fresh(1, 0);
    post(&mut ix, T0, [0; 3], [P; 3]);
    let now = T0 + 30;
    assert!(matches!(rules::register_round(&mut ix, T0 + 61, now), Err(ShadowError::NotStepAligned)));
    assert!(matches!(rules::register_round(&mut ix, T0, now), Err(ShadowError::StartNotInFuture)));
    assert_eq!(rules::register_round(&mut ix, T0 + 60, now).unwrap(), T0 + 60 + ROUND_SECS);
    assert!(matches!(rules::register_round(&mut ix, T0 + 60, now), Err(ShadowError::RoundExists)));
    for k in 1..ROUND_SLOTS as i64 {
        rules::register_round(&mut ix, T0 + 60 + k * 3_600, now).unwrap();
    }
    assert!(matches!(
        rules::register_round(&mut ix, T0 + 60 + 999 * 3_600, now),
        Err(ShadowError::RoundSlotsFull)
    ));
}

#[test]
fn deposit_after_start_rejected() {
    let mut r = Round::new(pk(9), T0, T0 + ROUND_SECS, 0);
    assert_eq!(rules::deposit(&mut r, Side::Back, 10, T0 - 1).unwrap(), 0);
    assert!(matches!(rules::deposit(&mut r, Side::Back, 10, T0), Err(ShadowError::DepositClosed)));
    assert!(matches!(
        rules::deposit(&mut r, Side::Fade, 10, T0 + 5),
        Err(ShadowError::DepositClosed)
    ));
    assert!(matches!(rules::deposit(&mut r, Side::Fade, 0, T0 - 5), Err(ShadowError::ZeroAmount)));
    r.status = RoundStatus::Live;
    assert!(matches!(
        rules::deposit(&mut r, Side::Fade, 10, T0 - 5),
        Err(ShadowError::WrongRoundStatus)
    ));
}

#[test]
fn deposit_offsets_follow_side_totals() {
    let mut r = Round::new(pk(9), T0, T0 + ROUND_SECS, 0);
    assert_eq!(rules::deposit(&mut r, Side::Back, 100, T0 - 9).unwrap(), 0);
    assert_eq!(rules::deposit(&mut r, Side::Fade, 70, T0 - 8).unwrap(), 0);
    assert_eq!(rules::deposit(&mut r, Side::Back, 50, T0 - 7).unwrap(), 100);
    assert_eq!(rules::deposit(&mut r, Side::Fade, 30, T0 - 6).unwrap(), 70);
    assert_eq!((r.back_total, r.fade_total, r.positions), (150, 100, 4));
}

/// Full round on a real index path: open, deposit, steps, start, settle, claim.
#[test]
fn full_round_flow_and_double_claim() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 120;
    let end = rules::register_round(&mut ix, start, T0 - 10).unwrap();
    let mut round = Round::new(pk(8), start, end, 0);

    let mut ps = [
        pos(1, Side::Back, 300, 0),
        pos(2, Side::Fade, 200, 0),
        pos(3, Side::Back, 100, 0),
    ];
    for p in ps.iter_mut() {
        p.offset = rules::deposit(&mut round, p.side, p.amount, T0 - 5).unwrap();
    }
    assert_eq!(ps[2].offset, 300);

    // start_round before start_ts: rejected.
    assert!(matches!(
        rules::start_round(&mut ix, &mut round, start - 1),
        Err(ShadowError::RoundNotStarted)
    ));
    // At start_ts but before post_step reached it: start value missing.
    assert!(matches!(
        rules::start_round(&mut ix, &mut round, start),
        Err(ShadowError::StartValueMissing)
    ));

    let w: Weights = [10_000, 0, 0];
    let mut ts = T0;
    let mut sol = P;
    while ts <= start {
        post(&mut ix, ts, w, [sol, P, P]);
        sol += P / 1_000;
        ts += 60;
    }
    let start_value = ix.value_at(start).unwrap();
    rules::start_round(&mut ix, &mut round, start + 30).unwrap();
    assert_eq!(round.status, RoundStatus::Live);
    assert_eq!(round.start_value, start_value);
    assert_eq!(round.matched_total, 200);

    // Settle too early: no end value yet.
    assert!(matches!(
        rules::settle_round(&mut ix, &mut round),
        Err(ShadowError::EndValueMissing)
    ));
    // Claim before settle: rejected.
    assert!(matches!(
        rules::claim(&mut round, &mut ps[0]),
        Err(ShadowError::WrongRoundStatus)
    ));

    let mut value_at_end = None;
    // Run 100 steps past end_ts, so end_ts has left the 64-entry value ring.
    while ts <= end + 6_000 {
        let o = post(&mut ix, ts, w, [sol, P, P]);
        if ts == end {
            value_at_end = Some(o.value);
        }
        sol += P / 2_000;
        ts += 60;
    }
    rules::settle_round(&mut ix, &mut round).unwrap();
    assert_eq!(round.status, RoundStatus::Settled);
    // The end value was captured at end_ts even though the ring moved on.
    assert_eq!(ix.value_at(end), None);
    assert_eq!(Some(round.end_value), value_at_end);
    assert!(round.end_value > round.start_value);
    assert_eq!(round.final_return, round_return(round.start_value, round.end_value).unwrap());
    assert!(ix.rounds.iter().all(|s| s.used == 0), "slot freed");

    let mut total = 0u64;
    for p in ps.iter_mut() {
        total += rules::claim(&mut round, p).unwrap();
    }
    // Back 300 (200 matched, 100 refund); Back #3 fully refunded; Fade 200 matched.
    assert_eq!(rules::claim_amount(&round, &pos(3, Side::Back, 100, 300)).unwrap(), 100);
    assert!(total <= 600);
    assert!(total >= 599);
    assert_eq!(round.paid_out, total);

    // Double claim.
    assert!(matches!(rules::claim(&mut round, &mut ps[0]), Err(ShadowError::AlreadyClaimed)));
    assert_eq!(round.paid_out, total);
}

#[test]
fn one_side_empty_is_refund_only() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 60;
    let end = rules::register_round(&mut ix, start, T0 - 1).unwrap();
    let mut round = Round::new(pk(8), start, end, 0);
    let mut a = pos(1, Side::Back, 500, 0);
    a.offset = rules::deposit(&mut round, Side::Back, 500, T0 - 1).unwrap();
    rules::start_round(&mut ix, &mut round, start).unwrap();
    assert!(round.refund_only);
    assert_eq!(round.status, RoundStatus::Settled);
    assert!(ix.rounds.iter().all(|s| s.used == 0));
    assert_eq!(rules::claim(&mut round, &mut a).unwrap(), 500);
    assert!(matches!(rules::claim(&mut round, &mut a), Err(ShadowError::AlreadyClaimed)));
}

/// SH-1: post_step stops before start_ts (keeper lost, down or paused).
/// After EXPIRE_AFTER_SECS past start_ts anyone can expire the round and every
/// position gets its full deposit back.
#[test]
fn open_round_without_start_value_expires_to_full_refund() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 120;
    let end = rules::register_round(&mut ix, start, T0 - 10).unwrap();
    let mut round = Round::new(pk(8), start, end, 0);
    let mut back = pos(1, Side::Back, 100, 0);
    let mut fade = pos(2, Side::Fade, 100, 0);
    back.offset = rules::deposit(&mut round, Side::Back, 100, T0 - 5).unwrap();
    fade.offset = rules::deposit(&mut round, Side::Fade, 100, T0 - 5).unwrap();

    // No post_step ever reaches start_ts: start and claim stay blocked.
    let late = end + 30 * 86_400;
    assert!(matches!(
        rules::start_round(&mut ix, &mut round, late),
        Err(ShadowError::StartValueMissing)
    ));
    assert!(matches!(rules::claim(&mut round, &mut back), Err(ShadowError::WrongRoundStatus)));

    // Too early to expire.
    assert!(matches!(
        rules::expire_round(&mut ix, &mut round, start + EXPIRE_AFTER_SECS - 1),
        Err(ShadowError::ExpiryNotReached)
    ));
    rules::expire_round(&mut ix, &mut round, start + EXPIRE_AFTER_SECS).unwrap();
    assert_eq!(round.status, RoundStatus::Settled);
    assert!(round.refund_only);
    assert!(ix.rounds.iter().all(|s| s.used == 0), "slot freed");
    assert_eq!(rules::claim(&mut round, &mut back).unwrap(), 100);
    assert_eq!(rules::claim(&mut round, &mut fade).unwrap(), 100);
    assert_eq!(round.paid_out, 200);
    // Expire twice: rejected.
    assert!(matches!(
        rules::expire_round(&mut ix, &mut round, late),
        Err(ShadowError::WrongRoundStatus)
    ));
}

/// SH-1: post_step stops after the round went live, before end_ts.
/// The matched stake is refunded in full, not paid at a return.
#[test]
fn live_round_without_end_value_expires_to_full_refund() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 120;
    let end = rules::register_round(&mut ix, start, T0 - 10).unwrap();
    let mut round = Round::new(pk(8), start, end, 0);
    let mut ps = [
        pos(1, Side::Back, 300, 0),
        pos(2, Side::Fade, 200, 0),
    ];
    for p in ps.iter_mut() {
        p.offset = rules::deposit(&mut round, p.side, p.amount, T0 - 5).unwrap();
    }
    let mut ts = T0;
    let mut sol = P;
    while ts <= start + 600 {
        post(&mut ix, ts, [10_000, 0, 0], [sol, P, P]);
        sol += P / 1_000;
        ts += 60;
    }
    rules::start_round(&mut ix, &mut round, start).unwrap();
    assert_eq!(round.status, RoundStatus::Live);
    assert_ne!(ix.value, INDEX_ONE, "the index moved before the keeper stopped");

    // The keeper stops. Settle and claim stay blocked.
    assert!(matches!(rules::settle_round(&mut ix, &mut round), Err(ShadowError::EndValueMissing)));
    // Expiry counts from end_ts for a live round.
    assert!(matches!(
        rules::expire_round(&mut ix, &mut round, end + EXPIRE_AFTER_SECS - 1),
        Err(ShadowError::ExpiryNotReached)
    ));
    rules::expire_round(&mut ix, &mut round, end + EXPIRE_AFTER_SECS).unwrap();
    assert_eq!(round.status, RoundStatus::Settled);
    assert!(round.refund_only);
    assert!(ix.rounds.iter().all(|s| s.used == 0), "slot freed");
    let paid: Vec<u64> = ps.iter_mut().map(|p| rules::claim(&mut round, p).unwrap()).collect();
    assert_eq!(paid, [300, 200]);
}

/// SH-1: expiry is only for a missing value. When post_step captured the
/// value, the normal path must be used, so a losing side cannot void the round.
#[test]
fn expire_rejected_when_the_value_was_captured() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 120;
    let end = rules::register_round(&mut ix, start, T0 - 10).unwrap();
    let mut round = Round::new(pk(8), start, end, 0);
    rules::deposit(&mut round, Side::Back, 100, T0 - 5).unwrap();
    rules::deposit(&mut round, Side::Fade, 100, T0 - 5).unwrap();
    let mut ts = T0;
    while ts <= start {
        post(&mut ix, ts, [0; 3], [P; 3]);
        ts += 60;
    }
    // Open round, start value captured: expire refused, start_round works.
    assert!(matches!(
        rules::expire_round(&mut ix, &mut round, start + EXPIRE_AFTER_SECS),
        Err(ShadowError::ValueCaptured)
    ));
    rules::start_round(&mut ix, &mut round, start + EXPIRE_AFTER_SECS).unwrap();
    while ts <= end {
        post(&mut ix, ts, [0; 3], [P; 3]);
        ts += 60;
    }
    // Live round, end value captured: expire refused, settle works.
    assert!(matches!(
        rules::expire_round(&mut ix, &mut round, end + EXPIRE_AFTER_SECS),
        Err(ShadowError::ValueCaptured)
    ));
    rules::settle_round(&mut ix, &mut round).unwrap();
    assert!(!round.refund_only);
}

#[test]
fn round_spanning_a_gap_uses_constant_value() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 180;
    let end = rules::register_round(&mut ix, start, T0 - 1).unwrap();
    post(&mut ix, T0, [10_000, 0, 0], [P; 3]);
    post(&mut ix, T0 + 60, [10_000, 0, 0], [P; 3]);
    let v = ix.value;
    // Gap over start_ts: captured start value is the (constant) value across the gap.
    post(&mut ix, T0 + 600, [0; 3], [2 * P; 3]);
    let s = ix.rounds.iter().find(|s| s.start_ts == start).unwrap();
    assert_eq!((s.has_start, s.start_value), (1, v));
    assert_eq!(s.end_ts, end);
}

/// Sum of claims never exceeds deposits, for random deposits and returns
/// (including returns beyond the cap, which payout saturates).
#[test]
fn claims_conserve_vault_funds() {
    let mut rng = Rng(0x5eed);
    for trial in 0..2_000 {
        let start = T0 + 60;
        let mut round = Round::new(pk(8), start, start + ROUND_SECS, 0);
        let n = 1 + rng.below(12) as usize;
        let mut ps = Vec::with_capacity(n);
        for i in 0..n {
            let side = if rng.below(2) == 0 { Side::Back } else { Side::Fade };
            let amount = 1 + rng.below(if trial % 3 == 0 { 10 } else { 1_000_000_000_000 });
            let mut p = pos(i as u8, side, amount, 0);
            p.offset = rules::deposit(&mut round, side, amount, start - 1).unwrap();
            ps.push(p);
        }
        let deposits = round.back_total + round.fade_total;
        let mut ix = IndexAccount::fresh(1, 0);
        ix.rounds[0] = slot(start, INDEX_ONE, 1);
        rules::start_round(&mut ix, &mut round, start).unwrap();
        if !round.refund_only {
            // Random final return in [-0.3, 0.3].
            let r = rng.below(600_000_001) as i64 - 300_000_000;
            round.final_return = r;
            round.status = RoundStatus::Settled;
        }
        let mut paid = 0u64;
        let mut matched = [0u64; 2];
        for p in ps.iter_mut() {
            let m = index_math::matched_amount(p.offset, p.amount, round.matched_total);
            matched[p.side.seed() as usize] += m;
            paid += rules::claim(&mut round, p).unwrap();
        }
        assert!(paid <= deposits, "trial {trial}: paid {paid} > deposits {deposits}");
        // Rounding dust is at most one unit per position.
        assert!(paid + n as u64 >= deposits, "trial {trial}: dust too large");
        if !round.refund_only {
            assert_eq!(matched, [round.matched_total; 2]);
        }
        assert_eq!(round.paid_out, paid);
    }
}

#[test]
fn claim_guard_catches_overpay() {
    // A corrupted round (matched_total above deposits) must not pay out more than deposits.
    let mut round = Round::new(pk(8), T0, T0 + ROUND_SECS, 0);
    round.back_total = 100;
    round.fade_total = 100;
    round.matched_total = 100;
    round.final_return = RETURN_CAP;
    round.status = RoundStatus::Settled;
    round.paid_out = 150;
    let mut p = pos(1, Side::Back, 100, 0);
    assert!(matches!(
        rules::claim(&mut round, &mut p),
        Err(ShadowError::PayoutExceedsDeposits)
    ));
    assert!(!p.claimed);
}

#[test]
fn account_sizes() {
    use anchor_lang::Space;
    let index = 8 + core::mem::size_of::<IndexAccount>();
    // Must fit one CPI allocation (10_240 bytes) for `init`.
    assert!(index <= 10_240, "index account is {index} bytes");
    assert_eq!(index, 2_824);
    const _: () = assert!(8 + Round::INIT_SPACE < 200);
    const _: () = assert!(8 + Position::INIT_SPACE < 100);
    const _: () = assert!(8 + Config::INIT_SPACE < 200);
}

// ---------------------------------------------------------------- round length argument

/// open_round(start_ts, duration_secs): duration is a multiple of 60 in
/// [MIN_ROUND_SECS, MAX_ROUND_SECS] and end_ts = start_ts + duration_secs.
#[test]
fn open_round_duration_bounds() {
    use shadow::constants::{MAX_ROUND_SECS, MIN_ROUND_SECS};
    assert_eq!((MIN_ROUND_SECS, MAX_ROUND_SECS), (300, 86_400));
    let start = T0 + 60;
    let now = T0;
    for bad in [0u32, 60, 240, 299, 301, 330, 359, 86_340 + 1, 86_460, 172_800, u32::MAX] {
        let mut ix = IndexAccount::fresh(1, 0);
        assert!(
            matches!(rules::open_round(&mut ix, start, bad, now), Err(ShadowError::RoundDuration)),
            "duration {bad} must be rejected"
        );
        assert!(ix.rounds.iter().all(|s| s.used == 0), "nothing registered for {bad}");
    }
    for ok in [300u32, 360, 3_600, 86_340, 86_400] {
        let mut ix = IndexAccount::fresh(1, 0);
        let end = rules::open_round(&mut ix, start, ok, now).unwrap();
        assert_eq!(end, start + i64::from(ok));
        let s = ix.rounds.iter().find(|s| s.used == 1).unwrap();
        assert_eq!((s.start_ts, s.end_ts), (start, end));
    }
    // The start checks still apply with a short duration.
    let mut ix = IndexAccount::fresh(1, 0);
    assert!(matches!(
        rules::open_round(&mut ix, start + 1, 300, now),
        Err(ShadowError::NotStepAligned)
    ));
    assert!(matches!(
        rules::open_round(&mut ix, now, 300, now),
        Err(ShadowError::StartNotInFuture)
    ));
}

/// A 5-minute round: deposit -> start -> settle -> claim inside one sitting.
#[test]
fn five_minute_round_full_flow() {
    let mut ix = IndexAccount::fresh(1, 0);
    let start = T0 + 120;
    let end = rules::open_round(&mut ix, start, 300, T0 - 10).unwrap();
    assert_eq!(end, start + 300);
    let mut round = Round::new(pk(8), start, end, 0);
    let mut back = pos(1, Side::Back, 1_000, 0);
    let mut fade = pos(2, Side::Fade, 1_000, 0);
    back.offset = rules::deposit(&mut round, Side::Back, 1_000, T0 - 5).unwrap();
    fade.offset = rules::deposit(&mut round, Side::Fade, 1_000, T0 - 5).unwrap();

    let mut ts = T0;
    let mut sol = P;
    while ts <= start {
        post(&mut ix, ts, [10_000, 0, 0], [sol, P, P]);
        sol += P / 1_000;
        ts += 60;
    }
    rules::start_round(&mut ix, &mut round, start).unwrap();
    assert!(matches!(rules::settle_round(&mut ix, &mut round), Err(ShadowError::EndValueMissing)));
    while ts <= end {
        post(&mut ix, ts, [10_000, 0, 0], [sol, P, P]);
        sol += P / 1_000;
        ts += 60;
    }
    rules::settle_round(&mut ix, &mut round).unwrap();
    assert!(round.final_return > 0, "SOL rose, 1x SOL index must rise");
    let b = rules::claim(&mut round, &mut back).unwrap();
    let f = rules::claim(&mut round, &mut fade).unwrap();
    assert!(b > 1_000 && f < 1_000);
    assert!(b + f <= 2_000);
    assert!(ix.rounds.iter().all(|s| s.used == 0), "slot freed");
}

/// Keeper loop with 5-minute rounds opening every 5 minutes for 10 hours
/// (120 rounds, far more than ROUND_SLOTS): settled rounds free their slots,
/// so open_round never runs out.
#[test]
fn short_rounds_opened_often_reuse_slots() {
    let mut ix = IndexAccount::fresh(1, 0);
    let mut rounds: Vec<Round> = Vec::new();
    let mut opened = 0usize;
    let mut max_used = 0usize;
    let mut ts = T0;
    while ts < T0 + 10 * 3_600 {
        post(&mut ix, ts, [5_000, 0, 0], [P + (ts - T0) as u64, P, P]);
        // Open the round that starts at the next 5-minute boundary + 5 minutes.
        if ts % 300 == 0 {
            let start = ts + 300;
            let end = rules::open_round(&mut ix, start, 300, ts).unwrap();
            let mut r = Round::new(pk(8), start, end, 0);
            rules::deposit(&mut r, Side::Back, 10, ts).unwrap();
            rules::deposit(&mut r, Side::Fade, 10, ts).unwrap();
            rounds.push(r);
            opened += 1;
        }
        for r in rounds.iter_mut() {
            if r.status == RoundStatus::Open && ts >= r.start_ts {
                rules::start_round(&mut ix, r, ts).unwrap();
            }
            if r.status == RoundStatus::Live && ts >= r.end_ts {
                rules::settle_round(&mut ix, r).unwrap();
            }
        }
        rounds.retain(|r| r.status != RoundStatus::Settled);
        max_used = max_used.max(ix.rounds.iter().filter(|s| s.used == 1).count());
        ts += 60;
    }
    assert!(opened > ROUND_SLOTS * 3, "opened {opened}");
    assert!(max_used <= 3, "at most open + live + settling: {max_used}");
}

/// Rounds that ended but are not settled keep their slot. When all slots are
/// held, open_round fails with RoundSlotsFull (no slot is silently reused);
/// one settle frees one slot. Ended rounds do not enter the live-round limit.
#[test]
fn ended_unsettled_short_rounds_hold_slots() {
    let mut ix = IndexAccount::fresh(1, 0);
    let mut rounds: Vec<Round> = Vec::new();
    for k in 0..ROUND_SLOTS as i64 {
        let start = T0 + 120 + k * 60;
        let end = rules::open_round(&mut ix, start, 300, T0 - 10).unwrap();
        rounds.push(Round::new(pk(8), start, end, 0));
    }
    for r in rounds.iter_mut() {
        rules::deposit(r, Side::Back, 10, T0 - 5).unwrap();
        rules::deposit(r, Side::Fade, 10, T0 - 5).unwrap();
    }
    let last_end = rounds.last().unwrap().end_ts;
    let mut ts = T0;
    while ts <= last_end + 600 {
        post(&mut ix, ts, [5_000, 0, 0], [P; 3]);
        for r in rounds.iter_mut() {
            if r.status == RoundStatus::Open && ts >= r.start_ts {
                rules::start_round(&mut ix, r, ts).unwrap();
            }
        }
        ts += 60;
    }
    // Every round ended (end value captured) but none is settled.
    assert!(ix.rounds.iter().all(|s| s.used == 1 && s.has_end == 1));
    let mut out = [0i64; ROUND_SLOTS];
    assert_eq!(rules::live_returns(&ix, ts, &mut out).unwrap(), 0, "ended rounds are not live");
    assert!(matches!(
        rules::open_round(&mut ix, ts + 60, 300, ts),
        Err(ShadowError::RoundSlotsFull)
    ));
    rules::settle_round(&mut ix, &mut rounds[0]).unwrap();
    assert!(rules::open_round(&mut ix, ts + 60, 300, ts).is_ok());
}
