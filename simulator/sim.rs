// Shadow payout attack search. No dependencies. Build: rustc -O sim.rs
// For each payout design and daily-vol level:
//   1. DP (5-minute decisions) finds the zero-skill weight policy that maximises E[SHORT payout].
//   2. Monte Carlo at 60 s buckets (Student-t df=3 returns, one-bucket lag, turnover fee) measures it.
//   3. The same policies run on real 1-minute SOL/BTC/ETH days, with both signs (zero skill by construction).
use std::fs;

const N_MIN: usize = 1440;
const DP_STEPS: usize = 288; // 5-minute decisions
const R_LO: f64 = -0.6;
const R_HI: f64 = 1.2;
const DR: f64 = 0.0005;
const NW: usize = 9; // weights 0, 0.25, ... 2.0

#[derive(Clone, Copy)]
struct Design {
    name: &'static str,
    k: f64,
    wmax: f64,
    log: bool,
    freeze: bool,
    taper_j: f64, // 0 = no taper
    clip: bool,   // clip each bucket return to +-taper_j and taper with the (1+r) factor
}

impl Design {
    fn cap(&self) -> f64 {
        0.5 / self.k
    }
    fn long(&self, r: f64) -> f64 {
        let x = if self.log { (1.0 + r).max(1e-9).ln() } else { r };
        (0.5 + self.k * x).clamp(0.0, 1.0)
    }
    fn short(&self, r: f64) -> f64 {
        1.0 - self.long(r)
    }
    fn frozen(&self, r: f64) -> bool {
        self.freeze && r.abs() >= self.cap()
    }
    fn ret(&self, rho: f64) -> f64 {
        if self.clip { rho.clamp(-self.taper_j, self.taper_j) } else { rho }
    }
    fn wlimit(&self, r: f64) -> f64 {
        if self.taper_j > 0.0 {
            let g = if self.clip { 1.0 + r } else { 1.0 };
            self.wmax.min(((self.cap() - r.abs()) / (self.taper_j * g)).max(0.0))
        } else {
            self.wmax
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn uni(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn normal2(&mut self) -> (f64, f64) {
        let (u, v) = (self.uni(), self.uni());
        let m = (-2.0 * u.ln()).sqrt();
        let a = 2.0 * std::f64::consts::PI * v;
        (m * a.cos(), m * a.sin())
    }
    // Student-t df=3 with unit variance
    fn t3(&mut self) -> f64 {
        let (z, a) = self.normal2();
        let (b, c) = self.normal2();
        let chi = (a * a + b * b + c * c) / 3.0;
        z / chi.sqrt() / 3f64.sqrt()
    }
}

fn t3_cdf(t: f64) -> f64 {
    let s = t / 3f64.sqrt();
    0.5 + (s / (1.0 + s * s) + s.atan()) / std::f64::consts::PI
}

// equal-probability atoms of a unit-variance t3
fn atoms(m: usize) -> Vec<f64> {
    let mut a: Vec<f64> = (0..m)
        .map(|i| {
            let p = (i as f64 + 0.5) / m as f64;
            let (mut lo, mut hi) = (-1e4, 1e4);
            for _ in 0..200 {
                let mid = 0.5 * (lo + hi);
                if t3_cdf(mid) < p { lo = mid } else { hi = mid }
            }
            0.5 * (lo + hi)
        })
        .collect();
    let var = a.iter().map(|x| x * x).sum::<f64>() / m as f64;
    for x in a.iter_mut() {
        *x /= var.sqrt();
    }
    a
}

fn grid_n() -> usize {
    ((R_HI - R_LO) / DR).round() as usize + 1
}

fn interp(v: &[f64], r: f64) -> f64 {
    let x = ((r - R_LO) / DR).clamp(0.0, (v.len() - 1) as f64);
    let i = (x.floor() as usize).min(v.len() - 2);
    let f = x - i as f64;
    v[i] * (1.0 - f) + v[i + 1] * f
}

// returns policy[t][ri] = weight index, and DP value at r=0
fn dp(d: &Design, sigma_daily: f64, at: &[f64], jp_min: f64, jsize: f64) -> (Vec<Vec<u8>>, f64) {
    let pj = jp_min * (N_MIN / DP_STEPS) as f64;
    let n = grid_n();
    let step_sd = sigma_daily / (DP_STEPS as f64).sqrt();
    let term: Vec<f64> = (0..n).map(|i| d.short(R_LO + i as f64 * DR)).collect();
    let mut v = term.clone();
    let mut pol = vec![vec![0u8; n]; DP_STEPS];
    for t in (0..DP_STEPS).rev() {
        let mut nv = vec![0.0; n];
        for i in 0..n {
            let r = R_LO + i as f64 * DR;
            if d.frozen(r) {
                nv[i] = term[i];
                continue;
            }
            let lim = d.wlimit(r);
            let (mut best, mut bw) = (v[i], 0u8); // w = 0 keeps r
            for wi in 1..NW {
                let w = wi as f64 * 0.25;
                if w > lim + 1e-12 { break }
                let mut s = 0.0;
                for a in at {
                    let r2 = (1.0 + r) * (1.0 + w * d.ret(a * step_sd)).max(0.0) - 1.0;
                    s += if d.frozen(r2) { d.short(r2) } else { interp(&v, r2) };
                }
                s /= at.len() as f64;
                if pj > 0.0 {
                    let mut sj = 0.0;
                    for sg in [1.0, -1.0] {
                        let r2 = (1.0 + r) * (1.0 + w * d.ret(sg * jsize)).max(0.0) - 1.0;
                        sj += 0.5 * if d.frozen(r2) { d.short(r2) } else { interp(&v, r2) };
                    }
                    s = (1.0 - pj) * s + pj * sj;
                }
                if s > best + 1e-12 { best = s; bw = wi as u8 }
            }
            nv[i] = best;
            pol[t][i] = bw;
        }
        v = nv;
    }
    let v0 = interp(&v, 0.0);
    (pol, v0)
}

// one epoch on a path of 60 s returns; returns (final r, hit freeze)
fn run_path(d: &Design, pol: Option<&Vec<Vec<u8>>>, rets: &mut dyn FnMut() -> Option<f64>, sign: f64, fee: f64) -> (f64, bool) {
    let mut r = 0.0f64;
    let mut w_eff = 0.0f64; // applied in the current bucket
    let mut k = 0usize;
    loop {
        // observation at bucket k: trader chooses desired weight knowing r
        let desired = match pol {
            Some(p) => {
                let t = (k * DP_STEPS / N_MIN).min(DP_STEPS - 1);
                let i = (((r - R_LO) / DR).round().clamp(0.0, (grid_n() - 1) as f64)) as usize;
                p[t][i] as f64 * 0.25
            }
            None => d.wmax,
        };
        let rho = match rets() { Some(x) => x, None => break };
        // protocol clips the effective weight with the taper at application time
        let w_apply = w_eff.min(d.wlimit(r));
        r = (1.0 + r) * (1.0 + sign * w_apply * d.ret(rho)).max(0.0) - 1.0;
        // lag: pending becomes effective, desired becomes pending; fee on the change
        let w_next = desired.min(d.wmax); // seen in bucket k, applies in bucket k+1
        r = (1.0 + r) * (1.0 - fee * (w_next - w_eff).abs()) - 1.0;
        w_eff = w_next;
        k += 1;
        if d.frozen(r) { return (r, true) }
    }
    (r, false)
}

struct Stat { n: f64, s: f64, s2: f64 }
impl Stat {
    fn new() -> Self { Stat { n: 0.0, s: 0.0, s2: 0.0 } }
    fn add(&mut self, x: f64) { self.n += 1.0; self.s += x; self.s2 += x * x }
    fn mean(&self) -> f64 { self.s / self.n }
    fn se(&self) -> f64 { ((self.s2 / self.n - self.mean().powi(2)).max(0.0) / self.n).sqrt() }
}

fn load(sym: &str, dir: &str) -> Vec<Vec<f64>> {
    // returns per UTC day: vector of 60 s simple returns
    let txt = match fs::read_to_string(format!("{dir}/{sym}.csv")) { Ok(t) => t, Err(_) => return vec![] };
    let mut days: Vec<Vec<f64>> = vec![];
    let (mut cur_day, mut prev) = (0u64, 0.0f64);
    for line in txt.lines() {
        let mut it = line.split(',');
        let ts: u64 = it.next().unwrap().parse().unwrap();
        let c: f64 = it.next().unwrap().parse().unwrap();
        let day = ts / 86_400_000;
        if day != cur_day { days.push(vec![]); cur_day = day }
        if prev > 0.0 { days.last_mut().unwrap().push(c / prev - 1.0) }
        prev = c;
    }
    days.into_iter().filter(|d| d.len() >= 1400).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).cloned().unwrap_or("data".into());
    let n_mc: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(200_000);
    let designs = [
        Design { name: "A current k2.5 w2 clamp@end", k: 2.5, wmax: 2.0, log: false, freeze: false, taper_j: 0.0, clip: false },
        Design { name: "B small k1.0 w2", k: 1.0, wmax: 2.0, log: false, freeze: false, taper_j: 0.0, clip: false },
        Design { name: "C small k0.5 w2", k: 0.5, wmax: 2.0, log: false, freeze: false, taper_j: 0.0, clip: false },
        Design { name: "D log payout k2.5 w2", k: 2.5, wmax: 2.0, log: true, freeze: false, taper_j: 0.0, clip: false },
        Design { name: "E k2.5 lev cap w1", k: 2.5, wmax: 1.0, log: false, freeze: false, taper_j: 0.0, clip: false },
        Design { name: "F freeze k2.5 w2", k: 2.5, wmax: 2.0, log: false, freeze: true, taper_j: 0.0, clip: false },
        Design { name: "G freeze+taper j2% k2.5", k: 2.5, wmax: 2.0, log: false, freeze: true, taper_j: 0.02, clip: false },
        Design { name: "H freeze+taper j5% k2.5", k: 2.5, wmax: 2.0, log: false, freeze: true, taper_j: 0.05, clip: false },
        Design { name: "I taper j5% + bucket clip 5% k2.5", k: 2.5, wmax: 2.0, log: false, freeze: true, taper_j: 0.05, clip: true },
        Design { name: "J taper j3% + bucket clip 3% k2.5", k: 2.5, wmax: 2.0, log: false, freeze: true, taper_j: 0.03, clip: true },
    ];
    let ladder = [0.02, 0.03, 0.04, 0.05, 0.06, 0.08, 0.10, 0.12];
    let fee: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let report: [(f64, f64, f64); 5] = [(0.03, 0.0, 0.0), (0.05, 0.0, 0.0), (0.08, 0.0, 0.0), (0.12, 0.0, 0.0), (0.08, 1.0 / 1440.0, 0.06)];
    println!("index turnover fee = {fee}");
    let at = atoms(61);

    let data: Vec<(&str, Vec<Vec<f64>>)> = ["SOLUSDT", "BTCUSDT", "ETHUSDT"].iter().map(|s| (*s, load(s, &dir))).collect();
    for (s, d) in &data {
        if d.is_empty() { continue }
        let mut vols: Vec<f64> = d.iter().map(|x| x.iter().map(|r| r * r).sum::<f64>().sqrt()).collect();
        let mut absr: Vec<f64> = d.iter().map(|x| (x.iter().fold(1.0, |a, r| a * (1.0 + r)) - 1.0).abs()).collect();
        vols.sort_by(|a, b| a.partial_cmp(b).unwrap());
        absr.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let q = |v: &Vec<f64>, p: f64| v[((v.len() - 1) as f64 * p) as usize];
        let mx = d.iter().flat_map(|x| x.iter()).fold(0.0f64, |a, r| a.max(r.abs()));
        let n3 = d.iter().flat_map(|x| x.iter()).filter(|r| r.abs() > 0.03).count();
        println!("DATA {s}: largest 1-minute move {:.2}%, count above 3%: {n3}", 100.0 * mx);
        println!("DATA {s}: days={} realized daily vol p10/p50/p90/max = {:.2}%/{:.2}%/{:.2}%/{:.2}%  |daily return| p50/p90 = {:.2}%/{:.2}%",
            d.len(), 100.0 * q(&vols, 0.1), 100.0 * q(&vols, 0.5), 100.0 * q(&vols, 0.9), 100.0 * vols[vols.len() - 1], 100.0 * q(&absr, 0.5), 100.0 * q(&absr, 0.9));
    }

    println!("\nedge = E[SHORT payout] - 0.5, shown in % of the 0.5 stake. +- is one standard error.");
    let data = std::sync::Arc::new(data);
    let at = std::sync::Arc::new(at);
    let handles: Vec<_> = designs.iter().map(|d| { let d = *d; let data = data.clone(); let at = at.clone(); std::thread::spawn(move || { let d = &d; let mut out = String::new();
        out.push_str(&format!("\n=== {} (cap at index {:+.0}%) ===", d.name, 100.0 * d.cap()));
        out.push('\n');
        let pols: Vec<(Vec<Vec<u8>>, f64)> = ladder.iter().map(|s| dp(d, *s, &at, 0.0, 0.0)).collect();
        for (sig, jp, js) in report {
            let (pol, v0) = &dp(d, sig, &at, jp, js);
            let sd = sig / (N_MIN as f64).sqrt();
            let mut rng = Rng(0xC0FFEE ^ (sig * 1e6) as u64 ^ ((js * 1e4) as u64) << 20);
            let (mut st, mut st_naive, mut hit, mut mr) = (Stat::new(), Stat::new(), 0.0, Stat::new());
            for _ in 0..n_mc {
                let mut k = 0;
                let mut f = || { if k < N_MIN { k += 1; Some(if jp > 0.0 && rng.uni() < jp { if rng.uni() < 0.5 { js } else { -js } } else { rng.t3() * sd }) } else { None } };
                let (r, h) = run_path(d, Some(pol), &mut f, 1.0, fee);
                st.add(d.short(r)); mr.add(r); if h { hit += 1.0 }
                let mut k2 = 0;
                let mut f2 = || { if k2 < N_MIN { k2 += 1; Some(if jp > 0.0 && rng.uni() < jp { if rng.uni() < 0.5 { js } else { -js } } else { rng.t3() * sd }) } else { None } };
                let (r2, _) = run_path(d, None, &mut f2, 1.0, fee);
                st_naive.add(d.short(r2));
            }
            out.push_str(&format!("  MC vol {:>4.0}%{}: attack edge {:+6.2}% +-{:.2} of stake | DP bound {:+6.2}% | always-2x (no shaping) {:+6.2}% +-{:.2} | mean r {:+.3}% | freeze hit {:.1}%",
                100.0 * sig, if jp > 0.0 { " + one 6% jump/day" } else { "" }, 200.0 * (st.mean() - 0.5), 200.0 * st.se(), 200.0 * (v0 - 0.5),
                200.0 * (st_naive.mean() - 0.5), 200.0 * st_naive.se(), 100.0 * mr.mean(), 100.0 * hit / n_mc as f64));
        out.push('\n');
        }
        // real data: policy chosen from the previous day's realized vol; both signs
        let (mut all, mut top, mut naive) = (Stat::new(), Stat::new(), Stat::new());
        let mut per_day: Vec<(f64, f64)> = vec![]; // (prev vol, edge)
        for (_, days) in data.iter() {
            for di in 1..days.len() {
                let pv = days[di - 1].iter().map(|r| r * r).sum::<f64>().sqrt();
                let li = (0..ladder.len()).min_by(|a, b| (ladder[*a] - pv).abs().partial_cmp(&(ladder[*b] - pv).abs()).unwrap()).unwrap();
                let mut e = 0.0;
                for sign in [1.0, -1.0] {
                    let mut it = days[di].iter();
                    let mut f = || it.next().copied();
                    let (r, _) = run_path(d, Some(&pols[li].0), &mut f, sign, fee);
                    e += 0.5 * d.short(r);
                    let mut it2 = days[di].iter();
                    let mut f2 = || it2.next().copied();
                    let (r2, _) = run_path(d, None, &mut f2, sign, fee);
                    naive.add(d.short(r2) - 0.5);
                }
                all.add(e - 0.5);
                per_day.push((pv, e - 0.5));
            }
        }
        if all.n > 0.0 {
            per_day.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            for x in per_day.iter().take(per_day.len() / 5) { top.add(x.1) }
            out.push_str(&format!("  REAL 1m data ({} asset-days, both signs): attack edge all days {:+.2}% +-{:.2} | top-20% vol days (picked by yesterday's vol) {:+.2}% +-{:.2} | always-2x {:+.2}% +-{:.2}",
                all.n, 200.0 * all.mean(), 200.0 * all.se(), 200.0 * top.mean(), 200.0 * top.se(), 200.0 * naive.mean(), 200.0 * naive.se()));
        out.push('\n');
        }
        // user-facing sensitivity: honest 1x-long SOL holder, LONG price move per day
        if let Some((_, days)) = data.iter().find(|x| x.0 == "SOLUSDT") {
            let mut mv: Vec<f64> = days.iter().map(|x| {
                let r = x.iter().fold(1.0, |a, q| a * (1.0 + q)) - 1.0;
                (d.long(r) - 0.5).abs()
            }).collect();
            if !mv.is_empty() {
                mv.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let med = mv[mv.len() / 2];
                let p90 = mv[mv.len() * 9 / 10];
                out.push_str(&format!("  SENSITIVITY (trader holds 1x SOL all day): LONG price moves median {:.3} / p90 {:.3} per 1.00 pair = {:.1}% / {:.1}% of stake; at 2x: about double",
                    med, p90, 200.0 * med, 200.0 * p90));
        out.push('\n');
            }
        }
            out }) }).collect();
    for h in handles { print!("{}", h.join().unwrap()); }

    // cross-test: the best design-A shaping policy and a churn policy, run under other designs
    println!("\n=== CROSS-TEST: design-A attack policy and churn policy under each design (MC, fee as given and fee 0.00035) ===");
    for (sig, jp, js) in [(0.08, 0.0, 0.0), (0.12, 0.0, 0.0), (0.08, 1.0 / 1440.0, 0.06)] {
        let (pol_a, _) = dp(&designs[0], sig, &at, jp, js);
        let sd = sig / (N_MIN as f64).sqrt();
        for di in [0usize, 5, 7, 8] {
            let d = &designs[di];
            let mut rng = Rng(0xABCDEF ^ (sig * 1e6) as u64 ^ (di as u64) << 32);
            let (mut st, mut ch0, mut chf) = (Stat::new(), Stat::new(), Stat::new());
            for _ in 0..n_mc {
                let mut k = 0;
                let mut f = || { if k < N_MIN { k += 1; Some(if jp > 0.0 && rng.uni() < jp { if rng.uni() < 0.5 { js } else { -js } } else { rng.t3() * sd }) } else { None } };
                let (r, _) = run_path(d, Some(&pol_a), &mut f, 1.0, fee);
                st.add(d.short(r));
            }
            for (fe, stt) in [(0.0, &mut ch0), (0.00035, &mut chf)] {
                for _ in 0..n_mc / 10 {
                    // churn: weight flips 0 <-> 2 every bucket
                    let (mut r, mut w, mut frozen) = (0.0f64, 0.0f64, false);
                    for k in 0..N_MIN {
                        let rho = rng.t3() * sd;
                        let wa = w.min(d.wlimit(r));
                        r = (1.0 + r) * (1.0 + wa * d.ret(rho)).max(0.0) - 1.0;
                        let wn = if k % 2 == 0 { 2.0 } else { 0.0 };
                        r = (1.0 + r) * (1.0 - fe * (wn - w).abs()) - 1.0;
                        w = wn;
                        if d.frozen(r) { frozen = true; break }
                    }
                    let _ = frozen;
                    stt.add(d.short(r));
                }
            }
            println!("  vol {:>3.0}%{} | {:<34} | A-policy edge {:+6.2}% +-{:.2} | churn, no index fee {:+6.2}% +-{:.2} | churn, index fee 3.5bps {:+7.2}%",
                100.0 * sig, if jp > 0.0 { "+jump" } else { "     " }, d.name, 200.0 * (st.mean() - 0.5), 200.0 * st.se(),
                200.0 * (ch0.mean() - 0.5), 200.0 * ch0.se(), 200.0 * (chf.mean() - 0.5));
        }
    }
}
