//! Conformance: integer index-math vs a float port of simulator/sim.rs design I
//! ("taper j5% + bucket clip 5% k2.5", wmax 2.0, freeze, clip).
//!
//! The float model below is copied from sim.rs (`Design::{cap,long,short,ret,wlimit}`
//! and the index update in `run_path`), extended from one weight to three assets:
//! the limit applies to gross leverage `sum |w|` and scales all weights by one factor.
//! Floats are used only here, in a test.

use index_math::*;

// ---- float reference (sim.rs design I) ----
const K: f64 = 2.5;
const WMAX: f64 = 2.0;
const TAPER_J: f64 = 0.05;

fn cap() -> f64 {
    0.5 / K
}
fn long(r: f64) -> f64 {
    (0.5 + K * r).clamp(0.0, 1.0)
}
fn short(r: f64) -> f64 {
    1.0 - long(r)
}
fn ret(rho: f64) -> f64 {
    rho.clamp(-TAPER_J, TAPER_J)
}
fn wlimit(r: f64) -> f64 {
    let g = 1.0 + r; // clip = true
    WMAX.min(((cap() - r.abs()) / (TAPER_J * g)).max(0.0))
}

/// One float step of design I. Weights are given in bps.
///
/// With `quantize = false` this is sim.rs exactly: the limit and the scaling are real.
/// With `quantize = true` it mirrors the two bps roundings of the integer code: the
/// limit floors to whole bps, and each scaled weight truncates to whole bps. The
/// truncation runs on the bps integers, so float representation error (e.g.
/// 3237.9999999999995 for an exact 3238) does not leak into the mirror.
fn ref_step(r: f64, w_bps: Weights, rho_raw: [f64; 3], quantize: bool) -> f64 {
    let gross_bps: i64 = w_bps.iter().map(|x| i64::from(x.unsigned_abs())).sum();
    let lim = wlimit(r);
    let w: [f64; 3] = if quantize {
        let lim_bps = (lim * 1e4).floor() as i64;
        if gross_bps > lim_bps {
            w_bps.map(|x| (i64::from(x) * lim_bps / gross_bps) as f64 / 1e4)
        } else {
            w_bps.map(|x| x as f64 / 1e4)
        }
    } else {
        let gross = gross_bps as f64 / 1e4;
        let f = if gross > lim { lim / gross } else { 1.0 };
        w_bps.map(|x| x as f64 / 1e4 * f)
    };
    let s: f64 = (0..3).map(|a| w[a] * ret(rho_raw[a])).sum();
    (1.0 + r) * (1.0 + s).max(0.0) - 1.0
}

// ---- deterministic paths ----
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn uni(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn sym(&mut self) -> f64 {
        2.0 * self.uni() - 1.0
    }
}

struct Path {
    name: &'static str,
    prices: Vec<[u64; 3]>, // 1e8 scale
    weights: Vec<Weights>, // applied weight per step (already lagged)
}

fn make_path(name: &'static str, seed: u64, steps: usize, drift: f64, vol: f64, jump_p: f64, w_fn: &dyn Fn(usize, &mut Rng) -> Weights) -> Path {
    let mut rng = Rng(seed);
    let mut p = [150.0f64, 60_000.0, 3_000.0];
    let mut prices = vec![p.map(to_px)];
    let mut weights = vec![];
    for k in 0..steps {
        for x in p.iter_mut() {
            let mut m = drift + vol * rng.sym();
            if rng.uni() < jump_p {
                m += if rng.uni() < 0.5 { 0.08 } else { -0.08 };
            }
            *x *= 1.0 + m;
        }
        prices.push(p.map(to_px));
        weights.push(w_fn(k, &mut rng));
    }
    Path { name, prices, weights }
}

fn to_px(x: f64) -> u64 {
    (x * 1e8).round() as u64
}

struct Report {
    /// Largest |I_int - I_float| / I_float over the path, both models run independently.
    global_index_err: f64,
    /// Largest payout difference at the end, relative to stake, independent runs.
    global_payout_err: f64,
    /// Largest one-step error: the float model takes one step from the integer state.
    local_step_err: f64,
    /// Steps where the taper limit (below 2x) cut the weights.
    binding_steps: u32,
    final_r_float: f64,
}

fn compare(path: &Path) -> Report {
    let stake: u64 = 1_000_000_000; // 1000 USDC
    let mut idx = INDEX_ONE;
    let mut r_f = 0.0f64;
    let mut rep = Report { global_index_err: 0.0, global_payout_err: 0.0, local_step_err: 0.0, binding_steps: 0, final_r_float: 0.0 };
    for k in 0..path.weights.len() {
        let (p0, p1) = (path.prices[k], path.prices[k + 1]);
        let w = path.weights[k];
        let rho_raw = [0, 1, 2].map(|a| p1[a] as f64 / p0[a] as f64 - 1.0);

        // integer step
        let r = round_return(INDEX_ONE, idx).unwrap();
        let lim = leverage_limit_bps(r).unwrap();
        let gross: u64 = w.iter().map(|x| u64::from(x.unsigned_abs())).sum();
        if gross > u64::from(lim) && lim < MAX_LEVERAGE_BPS {
            rep.binding_steps += 1;
        }
        let wl = apply_limit(w, r).unwrap();
        let mut rho = [0i64; 3];
        for a in 0..3 {
            rho[a] = step_return(p0[a], p1[a]).unwrap();
        }
        let next = step_index(idx, wl, rho).unwrap();

        // local: one float step from the integer state
        let r_int_f = r as f64 / 1e9;
        let local = ref_step(r_int_f, w, rho_raw, true);
        rep.local_step_err = rep.local_step_err.max(((next as f64 / 1e9) - (1.0 + local)).abs() / (1.0 + local));

        // global: independent float trajectory, exact float limit (no quantization)
        r_f = ref_step(r_f, w, rho_raw, false);
        idx = next;
        let i_f = 1.0 + r_f;
        rep.global_index_err = rep.global_index_err.max(((idx as f64 / 1e9) - i_f).abs() / i_f);
    }
    let r = round_return(INDEX_ONE, idx).unwrap();
    let back = payout(stake, Side::Back, r).unwrap() as f64;
    let fade = payout(stake, Side::Fade, r).unwrap() as f64;
    // in sim.rs a 1.00 pair pays long(r) to Back and short(r) to Fade; a pair is 2 * stake
    let back_f = 2.0 * stake as f64 * long(r_f);
    let fade_f = 2.0 * stake as f64 * short(r_f);
    rep.global_payout_err = (back - back_f).abs().max((fade - fade_f).abs()) / stake as f64;
    rep.final_r_float = r_f;
    rep
}

fn paths() -> Vec<Path> {
    vec![
        // A: calm day, 1x gross, limit never binds
        make_path("A calm 1x", 1, 1440, 0.0, 0.002, 0.0, &|_, _| [5_000, 3_000, -2_000]),
        // B: jumpy day, +-8% jumps hit the 5% clip, 0.5x gross with sign changes, limit never binds
        make_path("B jumps clip", 2, 1440, 0.0, 0.004, 0.01, &|k, _| if (k / 97) % 2 == 0 { [2_500, 1_500, 1_000] } else { [-2_000, 0, -3_000] }),
        // C: strong uptrend at 2x drives r into the taper zone, limit binds
        make_path("C trend taper", 3, 1440, 0.0006, 0.003, 0.0, &|_, _| [10_000, 5_000, 5_000]),
        // D: downtrend with jumps and random weights up to 2x per asset, limit binds
        make_path("D down random w", 4, 1440, -0.0005, 0.003, 0.003, &|_, rng| [0, 1, 2].map(|_| (rng.sym() * 20_000.0) as i32)),
        // E: jumpy day at 2x gross; drifts into the taper zone
        make_path("E jumps 2x", 2, 1440, 0.0, 0.004, 0.01, &|k, _| if (k / 97) % 2 == 0 { [10_000, 6_000, 4_000] } else { [-8_000, 0, -12_000] }),
    ]
}

/// Paths where the taper limit never binds: the two models, run independently for a
/// full 24 h round, agree within 1e-6 (index and payout).
#[test]
fn global_match_within_1e6_when_limit_does_not_bind() {
    for p in paths() {
        let rep = compare(&p);
        println!(
            "{}: final r_float={:+.6} binding_steps={} global_index_err={:.3e} global_payout_err/stake={:.3e} local_step_err={:.3e}",
            p.name, rep.final_r_float, rep.binding_steps, rep.global_index_err, rep.global_payout_err, rep.local_step_err
        );
        if rep.binding_steps == 0 {
            assert!(rep.global_index_err <= 1e-6, "{}: index rel err {:e}", p.name, rep.global_index_err);
            assert!(rep.global_payout_err <= 1e-6, "{}: payout err {:e}", p.name, rep.global_payout_err);
        }
    }
}

/// Every path, including those where the limit binds: one float step taken from the
/// integer state (with the two bps roundings mirrored) matches the integer step within
/// 1e-6. Independent runs drift apart in the taper zone because the limit is a step
/// function of r: a tiny r difference can move the floor by 1 bps (about 5e-6 of index).
#[test]
fn local_step_match_within_1e6_on_all_paths() {
    for p in paths() {
        let rep = compare(&p);
        assert!(rep.local_step_err <= 1e-6, "{}: local step err {:e}", p.name, rep.local_step_err);
    }
}

#[test]
fn paths_cover_the_cases() {
    let ps = paths();
    let reps: Vec<Report> = ps.iter().map(compare).collect();
    assert_eq!(reps[0].binding_steps, 0);
    assert_eq!(reps[1].binding_steps, 0);
    assert!(reps[2].binding_steps > 0);
    assert!(reps[3].binding_steps > 0);
    assert!(reps[4].binding_steps > 0);
    // B and E have raw moves beyond the clip
    for b in [&ps[1], &ps[4]] {
        let clipped = (0..b.weights.len()).any(|k| (0..3).any(|a| step_return(b.prices[k][a], b.prices[k + 1][a]).unwrap().abs() == STEP_CLIP));
        assert!(clipped);
    }
}

/// The integer limit equals the float limit floored to whole bps, or is one bps lower
/// (the one-unit margin), over a sweep of r.
#[test]
fn leverage_limit_matches_float_within_1bps() {
    let mut r = -RETURN_CAP - 10_000_000;
    while r <= RETURN_CAP + 10_000_000 {
        let int = leverage_limit_bps(r).unwrap() as f64;
        let fl = (wlimit(r as f64 / 1e9) * 1e4).floor();
        assert!(int <= fl && fl - int <= 1.0, "r={r} int={int} float={fl}");
        r += 77_777;
    }
}
