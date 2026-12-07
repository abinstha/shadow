//! `seed-demo`: fill the DB with realistic, deterministic demo data so the web
//! app can develop before the keeper runs. Every row has `source = 'demo'`.
//! Re-running deletes the old demo rows first; non-demo rows are untouched.
//!
//! Demo payouts here use plain integer math (floor). They only illustrate the
//! shape; the real numbers come from `index-math` via the keeper.

use std::collections::HashMap;

use rusqlite::{params, Connection, Transaction};

pub const DEMO: &str = "demo";

const HISTORY_HOURS: i64 = 48;
const STEP_SECS: i64 = 60;
const HOUR: i64 = 3_600;
const ROUND_SECS: i64 = 86_400;
const INDEX_ONE: i128 = 1_000_000_000;
const RET_ONE: i128 = 1_000_000_000;
const USDC: i64 = 1_000_000;
/// Demo prices at 1e8: SOL 140, BTC 95_000, ETH 3_300 USD.
const PRICES_1E8: [i64; 3] = [14_000_000_000, 9_500_000_000_000, 330_000_000_000];
const ASSET_NAMES: [&str; 3] = ["SOL", "BTC", "ETH"];
const TRADERS: usize = 12;
const WALLETS: usize = 6;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SeedSummary {
    pub indexes: usize,
    pub traders: usize,
    pub index_history: usize,
    pub trader_history: usize,
    pub rounds: usize,
    pub positions: usize,
    pub wallets: usize,
}

/// SplitMix64: small deterministic PRNG, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[lo, hi]` (inclusive). Requires `lo <= hi`.
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (hi - lo) as u64 + 1;
        lo + (self.next() % span) as i64
    }

    fn pubkey(&mut self) -> String {
        let mut b = [0u8; 32];
        for chunk in b.chunks_mut(8) {
            chunk.copy_from_slice(&self.next().to_le_bytes());
        }
        bs58::encode(b).into_string()
    }
}

fn err(msg: impl Into<String>) -> String {
    msg.into()
}

/// `a * b / c` in i128, checked, back to i64.
fn mul_div(a: i64, b: i64, c: i64) -> Result<i64, String> {
    let r = i128::from(a)
        .checked_mul(i128::from(b))
        .and_then(|x| x.checked_div(i128::from(c)))
        .ok_or_else(|| format!("mul_div overflow: {a} * {b} / {c}"))?;
    i64::try_from(r).map_err(|_| format!("mul_div out of i64: {a} * {b} / {c}"))
}

fn add(a: i64, b: i64) -> Result<i64, String> {
    a.checked_add(b).ok_or_else(|| format!("overflow: {a} + {b}"))
}

fn sub(a: i64, b: i64) -> Result<i64, String> {
    a.checked_sub(b).ok_or_else(|| format!("overflow: {a} - {b}"))
}

fn db(ctx: &str) -> impl Fn(rusqlite::Error) -> String + '_ {
    move |e| format!("{ctx}: {e}")
}

/// Delete all demo rows. Children first so foreign keys hold.
fn clear_demo(tx: &Transaction<'_>) -> Result<(), String> {
    for table in [
        "positions",
        "rounds",
        "index_history",
        "index_members",
        "indexes",
        "trader_positions",
        "trader_history",
        "traders",
        "wallets",
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE source = ?1"), [DEMO])
            .map_err(db(table))?;
    }
    Ok(())
}

/// `a * (1 ± 5r)` floored, checked to lie in `[0, 2a]`.
fn demo_payout(matched: i64, back: bool, r: i128) -> Result<i64, String> {
    let five_r = r.checked_mul(5).ok_or_else(|| err("5r overflow"))?;
    let factor = if back { RET_ONE + five_r } else { RET_ONE - five_r };
    let p = i128::from(matched)
        .checked_mul(factor)
        .ok_or_else(|| err("payout overflow"))?
        / RET_ONE;
    if p < 0 || p > 2 * i128::from(matched) {
        return Err(format!("demo payout {p} outside [0, 2*{matched}] (r = {r})"));
    }
    i64::try_from(p).map_err(|_| err("payout out of i64"))
}

/// Seed demo data as of `now` (unix seconds). Deterministic for a given `now`.
pub fn seed_demo(conn: &mut Connection, now: i64) -> Result<SeedSummary, String> {
    let now = now - now.rem_euclid(STEP_SECS);
    let mut rng = Rng(0x5348_4144_4f57_0001); // "SHADOW" + 1
    let mut s = SeedSummary::default();
    let tx = conn.transaction().map_err(db("begin"))?;
    clear_demo(&tx)?;

    let start = now - HISTORY_HOURS * HOUR;

    // ---- traders ----
    struct Trader {
        pubkey: String,
        equity: i64,
        w: [i64; 3],
    }
    let mut traders = Vec::with_capacity(TRADERS);
    for _ in 0..TRADERS {
        let pubkey = rng.pubkey();
        // Hourly history walked forward; the last point is the snapshot.
        let mut e = rng.range(5_000, 500_000) * USDC;
        let mut w = [0i64; 3];
        for wi in &mut w {
            // ~1 in 4 assets flat; else up to ±1.5x.
            *wi = if rng.range(0, 3) == 0 { 0 } else { rng.range(-15_000, 15_000) };
        }
        let mut pts = Vec::with_capacity(HISTORY_HOURS as usize + 1);
        for h in 0..=HISTORY_HOURS {
            if h > 0 {
                e = mul_div(e, 10_000 + rng.range(-200, 200), 10_000)?;
                for wi in w.iter_mut().filter(|wi| **wi != 0) {
                    *wi = (*wi + rng.range(-500, 500)).clamp(-20_000, 20_000);
                }
            }
            pts.push((start + h * HOUR, e, w));
        }
        let equity = e;
        tx.execute(
            "INSERT INTO traders (pubkey, equity, w_sol_bps, w_btc_bps, w_eth_bps, updated_ts, source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![pubkey, equity, w[0], w[1], w[2], now, DEMO],
        )
        .map_err(db("insert trader"))?;
        for (a, wi) in w.iter().enumerate() {
            if *wi == 0 {
                continue;
            }
            let notional = mul_div(equity, *wi, 10_000)?;
            // base_size (1e8) = notional (1e6 USD) * 1e10 / price (1e8)
            let base = mul_div(notional, 10_000_000_000, PRICES_1E8[a])?;
            tx.execute(
                "INSERT INTO trader_positions (trader, asset, base_size, notional, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![pubkey, ASSET_NAMES[a], base, notional, DEMO],
            )
            .map_err(db("insert trader position"))?;
        }
        for (ts, e, ww) in &pts {
            tx.execute(
                "INSERT INTO trader_history (trader, ts, equity, w_sol_bps, w_btc_bps, w_eth_bps, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![pubkey, ts, e, ww[0], ww[1], ww[2], DEMO],
            )
            .map_err(db("insert trader history"))?;
            s.trader_history += 1;
        }
        traders.push(Trader { pubkey, equity, w });
        s.traders += 1;
    }

    // ---- indexes ----
    let mut by_size: Vec<usize> = (0..TRADERS).collect();
    by_size.sort_by_key(|&i| {
        let t = &traders[i];
        std::cmp::Reverse(t.w.iter().map(|w| (w.abs() as i128) * t.equity as i128).sum::<i128>())
    });
    let mut by_equity: Vec<usize> = (0..TRADERS).collect();
    by_equity.sort_by_key(|&i| std::cmp::Reverse(traders[i].equity));
    let indexes = [
        ("top10-size", "Top 10 by open size", &by_size[..10]),
        ("top10-equity", "Top 10 by equity", &by_equity[..10]),
    ];

    let wallets: Vec<String> = (0..WALLETS).map(|_| rng.pubkey()).collect();
    for w in &wallets {
        tx.execute(
            "INSERT INTO wallets (pubkey, first_seen_ts, source) VALUES (?1, ?2, ?3)",
            params![w, start, DEMO],
        )
        .map_err(db("insert wallet"))?;
        s.wallets += 1;
    }

    for (id, name, members) in indexes {
        // Minute history: random walk, up to ±0.03% per step. Computed first
        // so the parent `indexes` row goes in before its history (FK).
        let mut series: Vec<(i64, i64)> = Vec::new();
        let mut v: i128 = INDEX_ONE;
        let mut ts = start;
        while ts <= now {
            series.push((ts, i64::try_from(v).map_err(|_| err("index value out of i64"))?));
            v = v
                .checked_mul(INDEX_ONE + i128::from(rng.range(-300_000, 300_000)))
                .ok_or_else(|| err("index value overflow"))?
                / INDEX_ONE;
            ts += STEP_SECS;
        }
        let values: HashMap<i64, i64> = series.iter().copied().collect();
        let last = *values.get(&now).ok_or_else(|| err("no index value at now"))?;
        tx.execute(
            "INSERT INTO indexes (id, name, value, last_step_ts, source) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, last, now, DEMO],
        )
        .map_err(db("insert index"))?;
        s.indexes += 1;
        for (ts, vi) in &series {
            tx.execute(
                "INSERT INTO index_history (index_id, ts, value, source) VALUES (?1, ?2, ?3, ?4)",
                params![id, ts, vi, DEMO],
            )
            .map_err(db("insert index history"))?;
            s.index_history += 1;
        }
        for (slot, &ti) in members.iter().enumerate() {
            tx.execute(
                "INSERT INTO index_members (index_id, slot, trader, source) VALUES (?1, ?2, ?3, ?4)",
                params![id, slot as i64, traders[ti].pubkey, DEMO],
            )
            .map_err(db("insert index member"))?;
        }

        // ---- rounds: one per hour; the next hour's round is 'open' ----
        let hour0 = now - now.rem_euclid(HOUR);
        for k in -(HISTORY_HOURS - 1)..=1 {
            let start_ts = hour0 + k * HOUR;
            let end_ts = start_ts + ROUND_SECS;
            let round_id = start_ts / HOUR;
            let status = if start_ts > now {
                "open"
            } else if end_ts <= now {
                "settled"
            } else {
                "live"
            };

            // Deposits, made before start. Offsets = side total before deposit.
            let n = rng.range(3, 8);
            let mut deps = Vec::new();
            let (mut back_total, mut fade_total) = (0i64, 0i64);
            for _ in 0..n {
                let owner = &wallets[rng.range(0, WALLETS as i64 - 1) as usize];
                let back = rng.range(0, 1) == 0;
                let amount = rng.range(10, 2_000) * USDC;
                let total = if back { &mut back_total } else { &mut fade_total };
                deps.push((rng.pubkey(), owner.clone(), back, amount, *total));
                *total = add(*total, amount)?;
            }
            let started = status != "open";
            let matched_total = if started { back_total.min(fade_total) } else { 0 };
            let start_value = if started {
                Some(*values.get(&start_ts).ok_or_else(|| err("no index value at round start"))?)
            } else {
                None
            };
            let final_return = match (status, start_value) {
                ("settled", Some(sv)) => {
                    let ev = *values.get(&end_ts).ok_or_else(|| err("no index value at round end"))?;
                    if sv == 0 {
                        return Err(err("round start value is zero"));
                    }
                    Some((i128::from(ev) - i128::from(sv)) * RET_ONE / i128::from(sv))
                }
                _ => None,
            };
            let final_return_i64 = final_return
                .map(|r| i64::try_from(r).map_err(|_| err("final_return out of i64")))
                .transpose()?;
            tx.execute(
                "INSERT INTO rounds (index_id, round_id, start_ts, end_ts, status, back_total, \
                 fade_total, matched_total, start_value, final_return, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    round_id,
                    start_ts,
                    end_ts,
                    status,
                    back_total,
                    fade_total,
                    matched_total,
                    start_value,
                    final_return_i64,
                    DEMO
                ],
            )
            .map_err(db("insert round"))?;
            s.rounds += 1;

            for (address, owner, back, amount, offset) in deps {
                let matched = if started {
                    Some(sub(matched_total, offset)?.clamp(0, amount))
                } else {
                    None
                };
                let payout = match (final_return, matched) {
                    (Some(r), Some(m)) => Some(add(demo_payout(m, back, r)?, sub(amount, m)?)?),
                    _ => None,
                };
                let claimed = payout.is_some() && rng.range(0, 2) > 0;
                tx.execute(
                    "INSERT INTO positions (address, owner, index_id, round_id, side, amount, \
                     offset_amount, matched, claimed, payout, source) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        address,
                        owner,
                        id,
                        round_id,
                        if back { "back" } else { "fade" },
                        amount,
                        offset,
                        matched,
                        claimed as i64,
                        payout,
                        DEMO
                    ],
                )
                .map_err(db("insert position"))?;
                s.positions += 1;
            }
        }
    }

    tx.commit().map_err(db("commit"))?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_payout_bounds() {
        assert_eq!(demo_payout(100, true, 0), Ok(100));
        // r = +10% -> back 1.5a, fade 0.5a
        assert_eq!(demo_payout(100, true, 100_000_000), Ok(150));
        assert_eq!(demo_payout(100, false, 100_000_000), Ok(50));
        // r = +20% -> back 2a, fade 0
        assert_eq!(demo_payout(100, true, 200_000_000), Ok(200));
        assert_eq!(demo_payout(100, false, 200_000_000), Ok(0));
        assert!(demo_payout(100, true, 250_000_000).is_err());
    }
}
