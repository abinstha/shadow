//! PROPERTY: with adversarial weights (up to +-2x per asset, so gross up to 6x before
//! the limit) and adversarial step returns (+-5% every step), the leverage limit keeps
//! |round_return| strictly below 0.20 for every live round, for 10_000 steps.
use index_math::*;

struct Rng(u64);
impl Rng {
    // splitmix64, same generator as simulator/sim.rs
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range_i64(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as u64) as i64
    }
}

#[derive(Clone, Copy, Debug)]
enum Strategy {
    /// Always push the index up as fast as allowed.
    PushUp,
    /// Always push the index down as fast as allowed.
    PushDown,
    /// Push away from zero for the live round with the largest |r|.
    Boundary,
    /// Flip the push direction every 700 steps.
    Flip,
    /// Random weights and random returns in +-6%.
    Random,
}

const STEPS: u64 = 10_000;
const ROUND_STEPS: u64 = 1_440; // 24 h of 60 s steps
const OPEN_EVERY: u64 = 60; // a new round every hour
const BASE_PRICE: u64 = 150 * 100_000_000;

struct Round {
    start_value: u64,
    start_step: u64,
}

/// Returns the largest |round_return| seen.
fn run(seed: u64, strat: Strategy, overlapping: bool) -> i64 {
    let mut rng = Rng(seed);
    let mut index = INDEX_ONE;
    let mut rounds: Vec<Round> = vec![Round { start_value: index, start_step: 0 }];
    // lag: weights observed at step k apply from step k + LAG_STEPS
    let mut pending: Vec<Weights> = vec![[0; ASSETS]; LAG_STEPS as usize];
    let mut max_abs_r = 0i64;

    for step in 0..STEPS {
        if overlapping {
            rounds.retain(|rd| step < rd.start_step + ROUND_STEPS);
            if step > 0 && step % OPEN_EVERY == 0 {
                rounds.push(Round { start_value: index, start_step: step });
            }
            assert!(rounds.len() <= MAX_LIVE_ROUNDS, "too many live rounds: {}", rounds.len());
        }
        let rets: Vec<i64> = rounds
            .iter()
            .map(|rd| round_return(rd.start_value, index).unwrap())
            .collect();
        for &r in &rets {
            assert!(r.abs() < RETURN_CAP, "step {step}: |r| reached cap: r={r} strat={strat:?} seed={seed}");
            max_abs_r = max_abs_r.max(r.abs());
        }

        // direction the adversary wants this step
        let dir: i64 = match strat {
            Strategy::PushUp => 1,
            Strategy::PushDown => -1,
            Strategy::Flip => if (step / 700) % 2 == 0 { 1 } else { -1 },
            Strategy::Boundary => {
                let r = rets.iter().copied().max_by_key(|r| r.abs()).unwrap_or(0);
                if r > 0 { 1 } else if r < 0 { -1 } else if rng.below(2) == 0 { 1 } else { -1 }
            }
            Strategy::Random => 0,
        };

        // adversarial desired weights: each asset +-2x (gross 6x), sometimes random
        let mut desired = [0i32; ASSETS];
        for w in desired.iter_mut() {
            *w = match rng.below(10) {
                0 => rng.range_i64(-20_000, 20_000) as i32,
                1 => 0,
                _ => if rng.below(2) == 0 { 20_000 } else { -20_000 },
            };
        }
        pending.push(desired);
        let w_eff = pending.remove(0);

        // the protocol applies the tightest limit over all live rounds at application time
        let lim = combined_limit_bps(&rets).unwrap();
        let w_apply = scale_to_limit(w_eff, lim).unwrap();
        let gross: u64 = w_apply.iter().map(|x| u64::from(x.unsigned_abs())).sum();
        assert!(gross <= u64::from(lim));
        assert!(lim <= MAX_LEVERAGE_BPS);

        // adversarial prices: each asset moves +-5% (or more, which the clip cuts)
        let mut rho = [0i64; ASSETS];
        for a in 0..ASSETS {
            let mv_bp: i64 = if dir == 0 {
                rng.range_i64(-600, 600)
            } else {
                // move in the direction that makes w * rho have sign dir
                let s = if w_apply[a] >= 0 { dir } else { -dir };
                let mag = match rng.below(8) { 0 => 900, 1 => 501, _ => 500 };
                s * mag
            };
            let p_next = u64::try_from(i128::from(BASE_PRICE) * i128::from(10_000 + mv_bp) / 10_000).unwrap();
            rho[a] = step_return(BASE_PRICE, p_next).unwrap();
            assert!(rho[a].abs() <= STEP_CLIP);
        }
        index = step_index(index, w_apply, rho).unwrap();
    }
    for rd in &rounds {
        let r = round_return(rd.start_value, index).unwrap();
        assert!(r.abs() < RETURN_CAP, "final |r| reached cap: r={r}");
        max_abs_r = max_abs_r.max(r.abs());
    }
    max_abs_r
}

#[test]
fn single_round_never_reaches_cap() {
    for seed in 0..20u64 {
        for strat in [Strategy::PushUp, Strategy::PushDown, Strategy::Boundary, Strategy::Flip, Strategy::Random] {
            let m = run(0xC0FFEE ^ seed, strat, false);
            if !matches!(strat, Strategy::Random) {
                // the adversary really gets close to the cap, so the test is not vacuous
                assert!(m > RETURN_CAP - 1_000_000, "strat {strat:?} only reached {m}");
            }
        }
    }
}

#[test]
fn overlapping_rounds_never_reach_cap() {
    for seed in 0..10u64 {
        for strat in [Strategy::PushUp, Strategy::PushDown, Strategy::Boundary, Strategy::Flip, Strategy::Random] {
            let m = run(0xBEEF ^ (seed << 8), strat, true);
            if !matches!(strat, Strategy::Random) {
                assert!(m > RETURN_CAP - 1_000_000, "strat {strat:?} only reached {m}");
            }
        }
    }
}

/// The strict bound needs the one-unit margin in `leverage_limit_bps`. Without it,
/// one full step from a reachable `r` lands exactly on the cap. This documents why.
#[test]
fn margin_is_needed_for_strict_bound() {
    // naive limit: floor((0.20 - |r|) / (0.05 (1 + r))) with no margin
    fn naive(r: i64) -> i64 {
        let num = i128::from(RETURN_CAP - r.abs()) * 10_000 * 1_000_000_000;
        let den = i128::from(STEP_CLIP) * i128::from(RET_ONE + r);
        (num / den).min(20_000) as i64
    }
    // find r on the grid where the naive limit is exact and binds below 2x
    let mut found = None;
    for r in (90_909_091i64..RETURN_CAP).step_by(1) {
        let num = i128::from(RETURN_CAP - r) * 10_000 * 1_000_000_000;
        let den = i128::from(STEP_CLIP) * i128::from(RET_ONE + r);
        if num % den == 0 {
            found = Some(r);
            break;
        }
    }
    let r = found.expect("an exact point exists");
    let l = naive(r);
    // index at start 1e9 and return r; one step at the naive limit and rho = +5%
    let index = (INDEX_ONE as i64 + r) as u64;
    let next = step_index(index, [l as i32, 0, 0], [STEP_CLIP, 0, 0]).unwrap();
    assert_eq!(round_return(INDEX_ONE, next).unwrap(), RETURN_CAP, "naive limit reaches the cap");
    // with the margin, the same step stays strictly below
    let lim = leverage_limit_bps(r).unwrap();
    let next = step_index(index, [lim as i32, 0, 0], [STEP_CLIP, 0, 0]).unwrap();
    assert!(round_return(INDEX_ONE, next).unwrap() < RETURN_CAP);
}
