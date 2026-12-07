//! Step-loop tests with fake price, trader and clock sources. No network.
//!
//! Expected index values are recomputed here straight from `index-math`
//! (lag, limit, step return, step index), not through `shadow::rules`, so the
//! keeper's program-rule path is checked against an independent computation.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use index_math::{
    apply_combined_limit, basket_weights, round_return, step_index, step_return, Weights, INDEX_ONE,
};
use keeper::engine::{IndexDef, Ranking, RoundTiming, INDEXES};
use keeper::{
    format_step, load_engine, Clock, Keeper, KeeperError, RunSummary, Store, TraderSource,
};
use phoenix_reader::{weights_bps, Position, TraderSnapshot};
use price_feed::{PriceError, PriceSource, Quote};
use rusqlite::params;
use solana_pubkey::Pubkey;

/// An hour boundary (1_800_000_000 = 500_000 × 3_600).
const H: i64 = 1_800_000_000;
const SRC: &str = "keeper-dry-run";
/// The hourly 24 h rounds these tests were written for.
const HOURLY: RoundTiming = RoundTiming {
    round_secs: 86_400,
    every_secs: 3_600,
};

// ---------------------------------------------------------------- fakes

#[derive(Clone)]
struct FakeClock(Arc<AtomicI64>);

impl Clock for FakeClock {
    fn now(&self) -> Result<i64, KeeperError> {
        Ok(self.0.load(Ordering::SeqCst))
    }
    async fn sleep_until(&self, ts: i64) {
        // The fetches "take" one second after the boundary.
        self.0.fetch_max(ts + 1, Ordering::SeqCst);
    }
}

type PriceFn = dyn Fn(i64) -> Option<[u64; 3]> + Send + Sync;

/// Prices as a function of the step boundary; `None` is an outage.
struct FakePrices {
    clock: Arc<AtomicI64>,
    f: Arc<PriceFn>,
}

impl PriceSource for FakePrices {
    async fn latest(&self) -> Result<[Quote; 3], PriceError> {
        let now = self.clock.load(Ordering::SeqCst);
        let step = now - now.rem_euclid(60);
        let p = (self.f)(step).ok_or_else(|| PriceError::Config("fake outage".into()))?;
        Ok(p.map(|price_1e8| Quote {
            price_1e8,
            publish_time: step,
            source: "fake",
        }))
    }
    fn name(&self) -> &'static str {
        "fake"
    }
}

type TraderFn = dyn Fn(i64) -> Vec<TraderSnapshot> + Send + Sync;

struct FakeTraders {
    clock: Arc<AtomicI64>,
    f: Arc<TraderFn>,
}

impl TraderSource for FakeTraders {
    async fn fetch(&self) -> Result<Vec<TraderSnapshot>, KeeperError> {
        let now = self.clock.load(Ordering::SeqCst);
        Ok((self.f)(now - now.rem_euclid(60)))
    }
}

// ---------------------------------------------------------------- data

fn pk(i: u8) -> Pubkey {
    Pubkey::new_from_array([i; 32])
}

fn pos(symbol: &str, base_lots: i64, bld: i8) -> Position {
    Position {
        asset_id: 0,
        symbol: symbol.to_string(),
        base_lots,
        base_lot_decimals: bld,
        notional_quote_lots: base_lots * 7,
        virtual_quote_lots: 0,
        unrealized_pnl_quote_lots: 0,
        unsettled_funding_quote_lots: 0,
    }
}

fn trader(i: u8, equity_usd: i64, positions: Vec<Position>) -> TraderSnapshot {
    TraderSnapshot {
        trader: pk(i),
        authority: None,
        gti_node: u32::from(i),
        equity_quote_lots: equity_usd * 1_000_000,
        collateral_quote_lots: equity_usd * 1_000_000,
        positions,
        spot: vec![],
        unpriced_spot_assets: vec![],
    }
}

/// 12 traders. Trader i has i × $1,000 equity and (13 − i) × 10 SOL long
/// (SOL base_lot_decimals = 2) plus a short of i × 0.01 BTC (bld = 4).
/// So open size ranks 1..=10 and equity ranks 12..=3.
fn twelve() -> Vec<TraderSnapshot> {
    (1..=12u8)
        .map(|i| {
            let i64i = i64::from(i);
            trader(
                i,
                i64i * 1_000,
                vec![
                    pos("SOL", (13 - i64i) * 10 * 100, 2),
                    pos("BTC", -i64i * 100, 4),
                    pos("HYPE", 5, 0),
                ],
            )
        })
        .collect()
}

/// SOL moves +1% then −1% each step; BTC +0.5% per step; ETH flat.
fn prices_at(step: i64) -> [u64; 3] {
    let k = (step / 60).rem_euclid(2) as u64;
    let n = ((step - H) / 60).max(0) as u64;
    [
        5_000_000_000 + k * 50_000_000,
        4_000_000_000_000 + n * 20_000_000_000,
        200_000_000_000,
    ]
}

fn keeper_with(
    store: Store,
    start: i64,
    prices: Arc<PriceFn>,
    traders: Arc<TraderFn>,
) -> Keeper<FakePrices, FakeTraders, FakeClock> {
    let t = Arc::new(AtomicI64::new(start));
    let engine = load_engine(&store, HOURLY).expect("engine");
    Keeper {
        prices: FakePrices {
            clock: t.clone(),
            f: prices,
        },
        traders: FakeTraders {
            clock: t.clone(),
            f: traders,
        },
        clock: FakeClock(t),
        engine,
        store,
    }
}

fn default_keeper(start: i64) -> Keeper<FakePrices, FakeTraders, FakeClock> {
    keeper_with(
        Store::open_memory(SRC).expect("db"),
        start,
        Arc::new(|s| Some(prices_at(s))),
        Arc::new(|_| twelve()),
    )
}

/// Step at `ts` with the clock one second past the boundary (as in `run`).
async fn step_at(
    k: &mut Keeper<FakePrices, FakeTraders, FakeClock>,
    ts: i64,
) -> Result<keeper::StepReport, KeeperError> {
    k.clock.0.store(ts + 1, Ordering::SeqCst);
    k.step(ts).await
}

fn history(store: &Store, id: &str) -> Vec<(i64, u64)> {
    let mut st = store
        .conn()
        .prepare("SELECT ts, value FROM index_history WHERE index_id = ?1 ORDER BY ts")
        .expect("prep");
    st.query_map([id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u64))
    })
    .expect("query")
    .collect::<Result<Vec<_>, _>>()
    .expect("rows")
}

fn members(store: &Store, id: &str) -> Vec<Pubkey> {
    let mut st = store
        .conn()
        .prepare("SELECT trader FROM index_members WHERE index_id = ?1 ORDER BY slot")
        .expect("prep");
    st.query_map([id], |r| r.get::<_, String>(0))
        .expect("query")
        .map(|s| s.expect("row").parse().expect("pubkey"))
        .collect()
}

fn count(store: &Store, sql: &str) -> i64 {
    store
        .conn()
        .query_row(sql, [], |r| r.get(0))
        .expect("count")
}

/// Basket of the given members at the given prices, via the reader and index-math.
fn basket(traders: &[TraderSnapshot], members: &[u8], prices: [u64; 3]) -> Weights {
    let ws: Vec<Weights> = members
        .iter()
        .map(|m| {
            let t = traders.iter().find(|t| t.trader == pk(*m)).expect("member");
            weights_bps(t, prices).expect("weights")
        })
        .collect();
    basket_weights(&ws).expect("basket")
}

fn rho(a: [u64; 3], b: [u64; 3]) -> [i64; 3] {
    [0, 1, 2].map(|i| step_return(a[i], b[i]).expect("rho"))
}

fn size_def() -> IndexDef {
    INDEXES[0]
}

// ---------------------------------------------------------------- tests

#[tokio::test]
async fn three_steps_match_independent_math_and_fill_tables() {
    let start = H + 600; // steps at H+660, H+720, H+780; no round is live yet
    let mut k = default_keeper(start);
    let sum = k.run(Some(3)).await.expect("run");
    assert_eq!(sum, RunSummary { ok: 3, failed: 0 });

    let ts = [H + 660, H + 720, H + 780];
    let p = ts.map(prices_at);
    let tr = twelve();
    assert_eq!(size_def().ranking, Ranking::TrackedOpenSize);
    let size_members: Vec<u8> = (1..=10).collect();
    let equity_members: Vec<u8> = (3..=12).rev().collect();

    for (id, m) in [
        ("top10-size", &size_members),
        ("top10-equity", &equity_members),
    ] {
        let obs1 = basket(&tr, m, p[0]);
        // Step 1 only records prices. Step 2 has no weights observed 2 steps back.
        // Step 3 applies step-1 weights under the 2x cap (no live round).
        let applied = apply_combined_limit(obs1, &[]).expect("limit");
        let v3 = step_index(INDEX_ONE, applied, rho(p[1], p[2])).expect("step");
        assert_ne!(v3, INDEX_ONE, "{id}: the test must move the index");
        assert_eq!(
            history(&k.store, id),
            vec![(ts[0], INDEX_ONE), (ts[1], INDEX_ONE), (ts[2], v3)],
            "{id}"
        );
        assert_eq!(
            members(&k.store, id),
            m.iter().map(|i| pk(*i)).collect::<Vec<_>>(),
            "{id}"
        );
        let (value, last): (i64, i64) = k
            .store
            .conn()
            .query_row(
                "SELECT value, last_step_ts FROM indexes WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("index row");
        assert_eq!((value as u64, last), (v3, ts[2]));
        // One round opened for the next hour, still open.
        let rounds: Vec<(i64, String, Option<i64>)> = k
            .store
            .conn()
            .prepare("SELECT round_id, status, start_value FROM rounds WHERE index_id = ?1")
            .expect("prep")
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .expect("q")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(rounds, vec![(H + 3600, "open".to_string(), None)]);
    }
    // Index weights are exactly what the program stored as last_applied.
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM traders"), 12);
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM trader_history"), 36);
    // SOL and BTC rows only (HYPE is not an index asset).
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM trader_positions"), 24);
    let (w_sol, size, eq): (i64, i64, i64) = k
        .store
        .conn()
        .query_row(
            "SELECT t.w_sol_bps, p.base_size, t.equity FROM traders t JOIN trader_positions p \
             ON p.trader = t.pubkey AND p.asset = 'SOL' WHERE t.pubkey = ?1",
            [pk(1).to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("trader 1");
    // 120 SOL at the step-3 SOL price ($50.50) on $1,000 equity = 6.06x.
    assert_eq!(
        (w_sol, size, eq),
        (60_600, 120 * 100_000_000, 1_000_000_000)
    );
}

#[tokio::test]
async fn failed_step_writes_nothing_and_next_step_is_a_gap() {
    let start = H + 600;
    let outage = H + 720;
    let mut k = keeper_with(
        Store::open_memory(SRC).expect("db"),
        start,
        Arc::new(move |s| (s != outage).then(|| prices_at(s))),
        Arc::new(|_| twelve()),
    );
    let sum = k.run(Some(5)).await.expect("run");
    assert_eq!(sum, RunSummary { ok: 4, failed: 1 });
    // Steps: 660 ok, 720 fails, 780 gap (rho 0), 840 lag slot 720 empty, 900 applies 780.
    let ts = [H + 660, H + 780, H + 840, H + 900];
    let tr = twelve();
    let obs_780 = basket(&tr, &(1..=10).collect::<Vec<_>>(), prices_at(H + 780));
    let applied = apply_combined_limit(obs_780, &[]).expect("limit");
    let v = step_index(
        INDEX_ONE,
        applied,
        rho(prices_at(H + 840), prices_at(H + 900)),
    )
    .expect("step");
    assert_eq!(
        history(&k.store, "top10-size"),
        vec![
            (ts[0], INDEX_ONE),
            (ts[1], INDEX_ONE),
            (ts[2], INDEX_ONE),
            (ts[3], v)
        ]
    );
    assert_eq!(
        count(&k.store, "SELECT COUNT(*) FROM trader_history"),
        12 * 4
    );
}

#[tokio::test]
async fn price_error_surfaces_from_step() {
    let mut k = keeper_with(
        Store::open_memory(SRC).expect("db"),
        H,
        Arc::new(|_| None),
        Arc::new(|_| twelve()),
    );
    let err = step_at(&mut k, H + 60).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("price source fake: config: fake outage"),
        "{err}"
    );
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM index_history"), 0);
}

#[tokio::test]
async fn rounds_open_hourly_start_and_settle_with_program_values() {
    let start = H + 3000;
    let mut k = default_keeper(start);
    // Steps H+3060 .. H+3600+86400+120.
    let steps = (3600 + 86_400 + 120 - 3000) / 60;
    let sum = k.run(Some(steps as u64)).await.expect("run");
    assert_eq!(sum.failed, 0);

    let hist: std::collections::HashMap<i64, u64> =
        history(&k.store, "top10-size").into_iter().collect();
    let first = H + 3600;
    let (status, sv, fr): (String, i64, i64) = k
        .store
        .conn()
        .query_row(
            "SELECT status, start_value, final_return FROM rounds WHERE index_id = 'top10-size' AND round_id = ?1",
            [first],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("first round");
    assert_eq!(status, "settled");
    assert_eq!(sv as u64, hist[&first]);
    let end_value = hist[&(first + 86_400)];
    assert_eq!(fr, round_return(sv as u64, end_value).expect("ret"));
    assert!(
        fr.abs() < 200_000_000,
        "round return {fr} must stay below 20%"
    );
    // 25 hourly rounds after the first are open or live; the first is settled.
    let live = count(
        &k.store,
        "SELECT COUNT(*) FROM rounds WHERE index_id = 'top10-size' AND status = 'live'",
    );
    let open = count(
        &k.store,
        "SELECT COUNT(*) FROM rounds WHERE index_id = 'top10-size' AND status = 'open'",
    );
    let settled = count(
        &k.store,
        "SELECT COUNT(*) FROM rounds WHERE index_id = 'top10-size' AND status = 'settled'",
    );
    assert_eq!((settled, live, open), (1, 24, 1));
    // Every live round's start value is the index value at its start_ts.
    let mut st = k
        .store
        .conn()
        .prepare("SELECT start_ts, start_value FROM rounds WHERE index_id = 'top10-size' AND status = 'live'")
        .expect("prep");
    for row in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .expect("q")
    {
        let (s, v) = row.expect("row");
        assert_eq!(v as u64, hist[&s], "round {s}");
    }
}

#[tokio::test]
/// F2: every live round shares one index value, so members freeze for the
/// index's life. A re-rank would change the members of rounds already live.
async fn members_never_change_while_rounds_share_the_index_and_missing_count_zero() {
    // From H+900 on, trader 1 leaves the snapshot and trader 13 has the largest size.
    let traders: Arc<TraderFn> = Arc::new(|step| {
        let mut v = twelve();
        if step >= H + 900 {
            v.retain(|t| t.trader != pk(1));
            v.push(trader(13, 50_000, vec![pos("SOL", 100_000, 2)]));
        }
        v
    });
    let mut k = keeper_with(
        Store::open_memory(SRC).expect("db"),
        H + 780,
        Arc::new(|s| Some(prices_at(s))),
        traders,
    );
    // Steps at H+840 (old set) and H+900 (trader 1 missing, members frozen).
    let r1 = step_at(&mut k, H + 840).await.expect("step 1");
    let r2 = step_at(&mut k, H + 900).await.expect("step 2");
    let size1 = &r1.indexes[0];
    let size2 = &r2.indexes[0];
    assert!(size1.members_changed);
    assert!(!size2.members_changed);
    assert_eq!(size2.members, size1.members);
    assert_eq!(size2.missing_members, 1);
    // Basket: trader 1 counts as zero weights, the divisor stays 10.
    let tr = twelve();
    let mut ws: Vec<Weights> = (2..=10u8)
        .map(|m| {
            weights_bps(
                tr.iter().find(|t| t.trader == pk(m)).expect("t"),
                prices_at(H + 900),
            )
            .expect("w")
        })
        .collect();
    ws.push([0; 3]);
    assert_eq!(size2.observed, basket_weights(&ws).expect("basket"));
    assert!(
        format_step(&r2).contains("missing=1"),
        "{}",
        format_step(&r2)
    );

    // At the hour the H+3600 round starts. The snapshot now ranks trader 13
    // first, but the members stay the same: the round starts on them.
    let r3 = step_at(&mut k, H + 3600).await.expect("step 3");
    assert!(!r3.indexes[0].members_changed);
    assert_eq!(r3.indexes[0].members, size1.members);
    assert!(!r3.indexes[0].members.contains(&pk(13)));
    assert_eq!(r3.indexes[0].missing_members, 1);
    assert_eq!(members(&k.store, "top10-size"), size1.members);
    // The same step starts the H+3600 round with this step's value and opens the next one.
    let changes: Vec<(i64, &str, Option<u64>)> = r3.indexes[0]
        .round_changes
        .iter()
        .map(|r| (r.start_ts, r.status.as_db(), r.start_value))
        .collect();
    assert_eq!(
        changes,
        [
            (H + 3600, "live", Some(r3.indexes[0].outcome.value)),
            (H + 7200, "open", None)
        ]
    );
    // An hour later the H+3600 round is live: its members must not change.
    let r4 = step_at(&mut k, H + 7200).await.expect("step 4");
    assert_eq!(r4.indexes[0].live_rounds, 2);
    assert!(!r4.indexes[0].members_changed);
    assert_eq!(r4.indexes[0].members, size1.members);
    assert_eq!(members(&k.store, "top10-size"), size1.members);
}

#[tokio::test]
async fn bad_member_weight_fails_the_step_but_bad_non_member_is_skipped() {
    // Trader 20: $1 equity, tiny SOL position with 9 lot decimals (not exact
    // at 1e8). It ranks last on both indexes, so it is only skipped.
    let traders: Arc<TraderFn> = Arc::new(|_| {
        let mut v = twelve();
        v.push(trader(20, 1, vec![pos("SOL", 1, 9)]));
        v
    });
    let mut k = keeper_with(
        Store::open_memory(SRC).expect("db"),
        H,
        Arc::new(|s| Some(prices_at(s))),
        traders,
    );
    let r = step_at(&mut k, H + 60).await.expect("step");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].0, pk(20));
    assert!(
        r.skipped[0].1.contains("base_lot_decimals 9"),
        "{}",
        r.skipped[0].1
    );
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM traders"), 12);

    // Trader 21: $1 equity and 10,000 BTC: the weight overflows i32 and it
    // ranks first by size. The step fails and writes nothing.
    let traders: Arc<TraderFn> = Arc::new(|_| {
        let mut v = twelve();
        v.push(trader(21, 1, vec![pos("BTC", 100_000_000, 4)]));
        v
    });
    let mut k = keeper_with(
        Store::open_memory(SRC).expect("db"),
        H,
        Arc::new(|s| Some(prices_at(s))),
        traders,
    );
    let err = step_at(&mut k, H + 60).await.unwrap_err();
    assert!(
        matches!(
            err,
            KeeperError::Member {
                index: "top10-size",
                ..
            }
        ),
        "{err}"
    );
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM index_history"), 0);
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM traders"), 0);
}

#[tokio::test]
async fn program_rules_reject_a_decreasing_publish_time() {
    let mut k = default_keeper(H);
    step_at(&mut k, H + 60).await.expect("step 1");
    // The price source now reports a publish time (H) before the last one (H+60).
    k.prices.clock = Arc::new(AtomicI64::new(H));
    let err = step_at(&mut k, H + 120).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("post_step failed: PublishTimeDecreased"),
        "{err}"
    );
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM index_history"), 2);
}

/// F1: a quote older than the program's MAX_PRICE_AGE_SECS fails the step
/// with the asset and its age, and writes nothing. No stale price is used.
#[tokio::test]
async fn stale_price_fails_the_step_and_names_the_asset() {
    use shadow::constants::MAX_PRICE_AGE_SECS;
    let mut k = default_keeper(H);
    step_at(&mut k, H + 60).await.expect("fresh step");
    // Prices keep the publish time H+60 while steps move on.
    k.prices.clock = Arc::new(AtomicI64::new(H + 61));
    let ok_ts = H + 60 + MAX_PRICE_AGE_SECS;
    step_at(&mut k, ok_ts)
        .await
        .expect("age == bound is accepted");
    let bad_ts = ok_ts + 60;
    let err = step_at(&mut k, bad_ts).await.unwrap_err();
    assert!(
        matches!(err, KeeperError::StalePrice { asset: "SOL", .. }),
        "{err}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains(&format!("is {}s before {bad_ts}", MAX_PRICE_AGE_SECS + 60)),
        "{msg}"
    );
    assert_eq!(count(&k.store, "SELECT COUNT(*) FROM index_history"), 4);
}

/// F1: the startup probe uses the same bound, so a stale default source
/// fails at startup instead of on every step.
#[test]
fn startup_probe_rejects_a_stale_source() {
    use shadow::constants::MAX_PRICE_AGE_SECS;
    let q = |publish_time| Quote {
        price_1e8: 1,
        publish_time,
        source: "fake",
    };
    let now = H;
    let fresh = [q(now), q(now - MAX_PRICE_AGE_SECS), q(now - 1)];
    assert!(keeper::engine::check_fresh(&fresh, now).is_ok());
    // Ages of the live Pyth shard-0 read on Dec 5: SOL 49 s, BTC 2258 s, ETH 34185 s.
    let stale = [q(now - 49), q(now - 2_258), q(now - 34_185)];
    let err = keeper::engine::check_fresh(&stale, now).unwrap_err();
    assert!(
        matches!(
            err,
            KeeperError::StalePrice {
                asset: "BTC",
                age: 2_258,
                ..
            }
        ),
        "{err}"
    );
}

#[tokio::test]
async fn resume_from_file_db_and_api_reads_keeper_rows() {
    let path = std::env::temp_dir().join(format!("keeper-resume-{}.sqlite", std::process::id()));
    let cleanup = |p: &std::path::Path| {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
        }
    };
    cleanup(&path);

    // First run: through the H+3600 round start.
    let mut a = keeper_with(
        Store::open_file(&path, SRC).expect("db"),
        H + 3300,
        Arc::new(|s| Some(prices_at(s))),
        Arc::new(|_| twelve()),
    );
    assert_eq!(a.run(Some(10)).await.expect("run").failed, 0);
    let before = a.engine.indexes.clone();
    let last_a = history(&a.store, "top10-size")
        .last()
        .copied()
        .expect("rows");
    drop(a);

    // Restart 10 minutes later.
    let mut b = keeper_with(
        Store::open_file(&path, SRC).expect("db"),
        last_a.0 + 600,
        Arc::new(|s| Some(prices_at(s))),
        Arc::new(|_| twelve()),
    );
    for (x, y) in before.iter().zip(&b.engine.indexes) {
        assert_eq!(x.account.value, y.account.value);
        assert_eq!(x.account.last_step_ts, y.resumed_after_ts);
        assert_eq!(y.account.last_step_ts, 0);
        assert_eq!(x.members, y.members);
        assert_eq!(x.rounds, y.rounds);
    }
    let r = step_at(&mut b, last_a.0 + 660)
        .await
        .expect("first step after restart");
    // The program's gap rule: value unchanged, rho = 0.
    assert!(!r.indexes[0].outcome.contiguous);
    assert_eq!(r.indexes[0].outcome.value, last_a.1);
    assert_eq!(b.run(Some(3)).await.expect("run").failed, 0);
    drop(b);

    // The read API serves the keeper's rows.
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let db = api::Db::new(api::open_file(&path).expect("api db"));
    for uri in [
        "/indexes",
        "/indexes/top10-size/rounds",
        "/indexes/top10-equity/history",
    ] {
        let resp = api::router(db.clone())
            .oneshot(Request::get(uri).body(Body::empty()).expect("req"))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK, "{uri}");
        let body = resp.into_body().collect().await.expect("body").to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&body).expect("json");
        if uri == "/indexes/top10-size/rounds" {
            let statuses: Vec<&str> = v
                .as_array()
                .expect("array")
                .iter()
                .map(|r| r["status"].as_str().expect("s"))
                .collect();
            assert_eq!(statuses, ["open", "live"], "{v}");
        }
        if uri == "/indexes" {
            assert_eq!(v.as_array().expect("array").len(), 2, "{v}");
            assert_eq!(v[0]["members"].as_array().map(|m| m.len()), Some(10), "{v}");
        }
    }
    cleanup(&path);
}

#[test]
fn refuses_to_mix_with_demo_rows() {
    let store = Store::open_memory(SRC).expect("db");
    store
        .conn()
        .execute(
            "INSERT INTO indexes (id, name, value, last_step_ts, source) VALUES (?1, 'x', 1, 1, 'demo')",
            params!["top10-size"],
        )
        .expect("insert");
    let err = load_engine(&store, HOURLY).unwrap_err();
    assert!(
        err.to_string().contains("written by source \"demo\""),
        "{err}"
    );
}

#[tokio::test]
async fn step_line_shows_prices_ages_weights_and_values() {
    let mut k = default_keeper(H + 600);
    step_at(&mut k, H + 660).await.expect("s1");
    step_at(&mut k, H + 720).await.expect("s2");
    // Prices published at H+780, but the clock reads H+1100: 320 s old.
    k.prices.clock = Arc::new(AtomicI64::new(H + 781));
    k.clock.0.store(H + 1100, Ordering::SeqCst);
    let r = k.step(H + 780).await.expect("s3");
    let line = format_step(&r);
    assert!(
        line.starts_with(&format!(
            "step ts={} src=fake SOL=50.50000000(age 320s STALE)",
            H + 780
        )),
        "{line}"
    );
    assert!(
        line.contains("BTC=42600.00000000(age 320s STALE)"),
        "{line}"
    );
    assert!(
        line.contains("| top10-size members=10 missing=0 obs=["),
        "{line}"
    );
    assert!(line.contains("| top10-equity members=10"), "{line}");
    assert!(line.contains("limit=20000"), "{line}");
    let value = keeper::runner::fixed(i128::from(r.indexes[0].outcome.value), 9);
    assert!(line.contains(&format!("value={value} live=0")), "{line}");
}

#[tokio::test]
async fn restart_right_at_the_next_boundary_keeps_stepping() {
    let path =
        std::env::temp_dir().join(format!("keeper-restart-next-{}.sqlite", std::process::id()));
    let cleanup = |p: &std::path::Path| {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
        }
    };
    cleanup(&path);
    let mut a = keeper_with(
        Store::open_file(&path, SRC).expect("db"),
        H + 600,
        Arc::new(|s| Some(prices_at(s))),
        Arc::new(|_| twelve()),
    );
    assert_eq!(a.run(Some(3)).await.expect("run").failed, 0);
    let last = history(&a.store, "top10-size")
        .last()
        .copied()
        .expect("rows");
    drop(a);
    // Restart within the same minute: the next step is last + 60.
    let mut b = keeper_with(
        Store::open_file(&path, SRC).expect("db"),
        last.0 + 1,
        Arc::new(|s| Some(prices_at(s))),
        Arc::new(|_| twelve()),
    );
    let r = step_at(&mut b, last.0 + 60)
        .await
        .expect("first step after a quick restart");
    // No stored prices: the program treats it like a gap (rho = 0, value unchanged).
    assert!(!r.indexes[0].outcome.contiguous);
    assert_eq!(r.indexes[0].outcome.rho, [0; 3]);
    assert_eq!(r.indexes[0].outcome.value, last.1);
    cleanup(&path);
}

/// (start_ts, end_ts, status, start_value, final_return)
type RoundDbRow = (i64, i64, String, Option<i64>, Option<i64>);

#[tokio::test]
async fn dry_run_rounds_use_the_configured_duration_and_period() {
    let short = RoundTiming {
        round_secs: 300,
        every_secs: 300,
    };
    let store = Store::open_memory(SRC).expect("db");
    let t = Arc::new(AtomicI64::new(H + 10));
    let mut k = Keeper {
        prices: FakePrices {
            clock: t.clone(),
            f: Arc::new(|s| Some(prices_at(s))),
        },
        traders: FakeTraders {
            clock: t.clone(),
            f: Arc::new(|_| twelve()),
        },
        clock: FakeClock(t),
        engine: load_engine(&store, short).expect("engine"),
        store,
    };
    // Steps H+60 .. H+900.
    assert_eq!(k.run(Some(15)).await.expect("run").failed, 0);
    let hist: std::collections::HashMap<i64, u64> =
        history(&k.store, "top10-size").into_iter().collect();
    let mut st = k
        .store
        .conn()
        .prepare(
            "SELECT start_ts, end_ts, status, start_value, final_return FROM rounds \
             WHERE index_id = 'top10-size' ORDER BY start_ts",
        )
        .expect("prep");
    let rows: Vec<RoundDbRow> = st
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .expect("q")
        .collect::<Result<_, _>>()
        .expect("rows");
    let starts: Vec<i64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(starts, [H + 300, H + 600, H + 900, H + 1200]);
    for (s, e, status, sv, fr) in &rows {
        assert_eq!(e - s, 300);
        if *s + 300 <= H + 900 {
            assert_eq!(status, "settled");
            let want = round_return(hist[s], hist[e]).expect("r");
            assert_eq!((sv.map(|v| v as u64), *fr), (Some(hist[s]), Some(want)));
        }
    }
}
