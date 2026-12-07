//! Round 3 (open combos) keeper tests against the in-memory fake chain.
//!
//! The fake chain runs `shadow::combo` (the program's own rules). Expected
//! round values are recomputed here from `phoenix-reader` weights and
//! `index-math`, step by step, not through the keeper or `combo::replay`.

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use http_body_util::BodyExt;
use index_math::{
    apply_limit, basket_weights, matched_amount, payout, round_return, step_index, step_return,
    Weights, INDEX_ONE,
};
use keeper::chain::{Chain, Tx};
use keeper::combo::{
    combo_mirror, observe_feed, plan_combo_ops, plan_preset_opens, preset_members, ComboOp, ComboTiming,
    OpenPlan, PresetLabel, Preset, PRESETS,
};
use keeper::submit::{ensure_index, SubmitKeeper, DEMO_INDEX};
use keeper::Store;
use phoenix_reader::{weights_bps, TraderSnapshot};
use shadow::state::{ComboRound, Feed, RoundStatus, Side};
use solana_pubkey::Pubkey;
use tower::ServiceExt;

const COMBO_SHORT: ComboTiming = ComboTiming {
    round_secs: 300,
    every_secs: 300,
};

// ---------------------------------------------------------------- presets

/// Weights with the net direction `d` on SOL only.
fn dir(ds: &[i32]) -> Vec<Weights> {
    ds.iter().map(|d| [*d, 0, 0]).collect()
}

#[test]
fn presets_pick_members_from_the_universe_weights() {
    let w = dir(&[100, -50, 300, 0, -400, 200, 50, -10, -20, -30, 500, 10]);
    assert_eq!(
        preset_members(Preset::Top10, &w).expect("top10"),
        (0..10).collect::<Vec<u8>>()
    );
    assert_eq!(
        preset_members(Preset::Top5, &w).expect("top5"),
        vec![0, 1, 2, 3, 4]
    );
    // Net long: slots 10 (500), 2, 5, 0, 6, 11; members are sorted by slot.
    assert_eq!(
        preset_members(Preset::BiggestLongs, &w).expect("longs"),
        vec![0, 2, 5, 6, 10, 11]
    );
    assert_eq!(
        preset_members(Preset::BiggestShorts, &w).expect("shorts"),
        vec![1, 4, 7, 8, 9]
    );
    // Direction is the sum over SOL, BTC and ETH, not one asset.
    let mixed: Vec<Weights> = vec![[500, -600, 0]; 5]
        .into_iter()
        .chain(vec![[0, 0, 1]; 5])
        .collect();
    assert_eq!(
        preset_members(Preset::BiggestShorts, &mixed).expect("shorts"),
        vec![0, 1, 2, 3, 4]
    );
    assert_eq!(
        preset_members(Preset::BiggestLongs, &mixed).expect("longs"),
        vec![5, 6, 7, 8, 9]
    );
    // More than 10 longs: the 10 largest (ties by lower slot).
    let many = dir(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(
        preset_members(Preset::BiggestLongs, &many).expect("longs"),
        (2..12).collect::<Vec<u8>>()
    );
    // Too few: an error that names the count, never a smaller or padded combo.
    let err = preset_members(Preset::BiggestShorts, &dir(&[1, -1, -2, -3, -4, 5])).unwrap_err();
    assert!(err.contains("4") && err.contains("short"), "{err}");
    let err = preset_members(Preset::Top10, &dir(&[1; 9])).unwrap_err();
    assert!(err.contains("9"), "{err}");
    // Exactly enough traders is enough.
    assert_eq!(
        preset_members(Preset::Top10, &dir(&[1; 10])).expect("top10 of 10"),
        (0..10).collect::<Vec<u8>>()
    );
    assert_eq!(
        PRESETS.map(Preset::name),
        ["Top 10", "Top 5", "Biggest longs", "Biggest shorts"]
    );
}

// ---------------------------------------------------------------- observe_feed

#[test]
fn feed_weights_cover_the_universe_and_count_missing_traders() {
    let prices = prices_at(T);
    let snap = snapshot();
    let obs = observe_feed(&universe(), &snap, prices, T).expect("obs");
    assert_eq!(obs.missing, 1, "trader 20 is not in the snapshot");
    assert_eq!(obs.slots.len(), 20);
    assert_eq!(obs.slots[19].equity, None);
    assert_eq!(obs.weights.to_vec(), slot_weights(prices));
    // Every snapshot trader gets a row (trader 21 too: it is not in the universe).
    assert_eq!(obs.rows.len(), 20);
    // A short universe leaves the other slots at zero.
    let five: Vec<Pubkey> = universe().into_iter().take(5).collect();
    let obs = observe_feed(&five, &snap, prices, T).expect("obs");
    assert_eq!((obs.slots.len(), obs.missing), (5, 0));
    assert!(obs.weights[5..].iter().all(|w| *w == [0, 0, 0]));
    // More than the program's 20 slots is an error.
    let too_many: Vec<Pubkey> = (1..=21u8).map(pk).collect();
    let err = observe_feed(&too_many, &snap, prices, T).unwrap_err();
    assert!(err.to_string().contains("21"), "{err}");
}

// ---------------------------------------------------------------- plan_combo_ops

fn feed_at(last_ts: i64) -> Box<Feed> {
    let mut f = Box::new(Feed::fresh(0));
    f.universe_len = 20;
    f.universe_epoch = 1;
    f.last_ts = last_ts;
    f
}

fn combo_round(members: &[u8], start: i64, end: i64, status: RoundStatus) -> ComboRound {
    let mut m = [0u8; 10];
    m[..members.len()].copy_from_slice(members);
    ComboRound {
        members: m,
        members_len: members.len() as u8,
        universe_epoch: 1,
        opener: Pubkey::default(),
        start_ts: start,
        end_ts: end,
        end_value: 0,
        back_total: 5,
        fade_total: 5,
        matched_total: 0,
        final_return: 0,
        status,
        refund_only: false,
        paid_out: 0,
        positions: 2,
        bump: 0,
    }
}

#[test]
fn combo_ops_start_settle_and_expire_every_round() {
    let m = [0u8, 1, 2, 3, 4];
    let now = T + 900;
    let feed = feed_at(T + 900);
    let k = |i: u8| Pubkey::new_from_array([i; 32]);
    let rounds = vec![
        // Open, start passed: start.
        (k(1), combo_round(&m, T + 900, T + 1200, RoundStatus::Open)),
        // Open, start ahead: nothing.
        (k(2), combo_round(&m, T + 1200, T + 1500, RoundStatus::Open)),
        // Live, the feed reached end_ts: settle.
        (k(3), combo_round(&m, T + 600, T + 900, RoundStatus::Live)),
        // Live, end ahead: nothing.
        (k(4), combo_round(&m, T + 660, T + 960, RoundStatus::Live)),
        // Live, the ring no longer holds start - 2 steps: expire.
        (k(5), combo_round(&m, T - 900, T - 600, RoundStatus::Live)),
        // Settled: nothing.
        (k(6), combo_round(&m, T, T + 300, RoundStatus::Settled)),
        // Open, start passed, one side empty: refund-only start, sent last
        // (anyone can open empty rounds for free).
        (k(8), {
            let mut r = combo_round(&m, T + 600, T + 900, RoundStatus::Open);
            r.fade_total = 0;
            r
        }),
    ];
    let ops = plan_combo_ops(&feed, &rounds, now).expect("plan");
    assert_eq!(
        ops,
        vec![
            ComboOp::Settle {
                round: k(3),
                start_ts: T + 600
            },
            ComboOp::Start {
                round: k(1),
                start_ts: T + 900
            },
            ComboOp::Expire {
                round: k(5),
                start_ts: T - 900
            },
            ComboOp::StartRefund {
                round: k(8),
                start_ts: T + 600
            },
        ]
    );
    assert_eq!(ops[3].tx(), Tx::StartComboRound { round: k(8) });
    // The feed stopped before end_ts: no expiry until 24 h after end_ts.
    let stuck = vec![(k(7), combo_round(&m, T, T + 300, RoundStatus::Live))];
    let feed = feed_at(T + 240);
    assert!(plan_combo_ops(&feed, &stuck, T + 300 + 86_399)
        .expect("plan")
        .is_empty());
    assert_eq!(
        plan_combo_ops(&feed, &stuck, T + 300 + 86_400).expect("plan"),
        vec![ComboOp::Expire {
            round: k(7),
            start_ts: T
        }]
    );
}

// ---------------------------------------------------------------- plan_preset_opens

#[test]
fn preset_opens_keep_two_starts_ahead_and_never_open_twice() {
    // Slots 0..4 are the only longs, so "Biggest longs" has the "Top 5" members.
    let w = dir(&[
        50, 40, 30, 20, 10, -1, -2, -3, -4, -5, -6, -7, -8, -9, -10, -11, -12, -13, -14, -15,
    ]);
    let top10: Vec<u8> = (0..10).collect();
    let user_top10 = shadow_client::combo_round_pda(&top10, T + 300).0;
    let on_chain: HashSet<Pubkey> = [user_top10].into_iter().collect();
    let labelled_top10_600 = shadow_client::combo_round_pda(&top10, T + 600).0;
    let labels = vec![PresetLabel {
        round: labelled_top10_600,
        name: "Top 10".into(),
        start_ts: T + 600,
    }];
    let plans = plan_preset_opens(&w, &on_chain, &labels, T + 5, COMBO_SHORT).expect("plan");
    let top5: Vec<u8> = vec![0, 1, 2, 3, 4];
    let shorts: Vec<u8> = (10..20).collect();
    let mut want = Vec::new();
    for start in [T + 300, T + 600] {
        if start == T + 300 {
            // A user already opened the same members at this start: label it.
            want.push(OpenPlan::Label {
                preset: Preset::Top10,
                start_ts: start,
                round: user_top10,
            });
        }
        want.push(OpenPlan::Open {
            preset: Preset::Top5,
            members: top5.clone(),
            start_ts: start,
            round: shadow_client::combo_round_pda(&top5, start).0,
        });
        want.push(OpenPlan::Skip {
            preset: Preset::BiggestLongs,
            start_ts: start,
            reason: "same members as Top 5".into(),
        });
        want.push(OpenPlan::Open {
            preset: Preset::BiggestShorts,
            members: shorts.clone(),
            start_ts: start,
            round: shadow_client::combo_round_pda(&shorts, start).0,
        });
    }
    assert_eq!(plans, want);

    // 5 s before T + 300: that start is too close; only T + 600 is planned.
    let plans = plan_preset_opens(&w, &HashSet::new(), &[], T + 295, COMBO_SHORT).expect("plan");
    assert!(plans.iter().all(|p| p.start_ts() == T + 600), "{plans:?}");
    assert_eq!(plans.len(), 4);

    // A label at the same start with the same members (another preset name)
    // makes the preset share it; a label at another start does not.
    let top5_600 = shadow_client::combo_round_pda(&top5, T + 600).0;
    let labels = vec![
        PresetLabel {
            round: top5_600,
            name: "Custom".into(),
            start_ts: T + 600,
        },
        PresetLabel {
            round: shadow_client::combo_round_pda(&shorts, T + 300).0,
            name: "Custom".into(),
            start_ts: T + 900,
        },
    ];
    let plans = plan_preset_opens(&w, &HashSet::new(), &labels, T + 5, COMBO_SHORT).expect("plan");
    assert!(plans.contains(&OpenPlan::Skip {
        preset: Preset::Top5,
        start_ts: T + 600,
        reason: "same members as Custom".into(),
    }));
    assert!(plans.contains(&OpenPlan::Open {
        preset: Preset::BiggestShorts,
        members: shorts.clone(),
        start_ts: T + 300,
        round: shadow_client::combo_round_pda(&shorts, T + 300).0,
    }));
}

#[test]
fn combo_mirror_rows_follow_the_round_status_and_check_the_replay() {
    let clock = Arc::new(AtomicI64::new(T + 1));
    let chain = FakeChain::new(clock.clone(), true);
    chain.set_universe(&universe());
    let (m_a, m_b): (Vec<u8>, Vec<u8>) = (vec![0, 1, 2, 3, 4], vec![5, 6, 7, 8, 9]);
    // A: both sides, settles. B: one side, refund-only. C: open, not started.
    let a = chain.open_user_combo(&m_a, T + 300, 300, owner(70));
    let b = chain.open_user_combo(&m_b, T + 300, 300, owner(70));
    let c = chain.open_user_combo(&m_a, T + 900, 300, owner(70));
    chain.deposit_combo(a, owner(71), Side::Back, 3_000_000);
    chain.deposit_combo(a, owner(72), Side::Fade, 2_000_000);
    chain.deposit_combo(b, owner(71), Side::Back, 5_000_000);
    chain.deposit_combo(c, owner(71), Side::Back, 7_000_000);
    for ts in (T + 60..=T + 600).step_by(60) {
        clock.store(ts, Ordering::SeqCst);
        let w: [Weights; 20] = slot_weights(prices_at(ts)).try_into().expect("20");
        chain
            .send(&Tx::PostFeed {
                step_ts: ts,
                prices: prices_at(ts),
                publish_times: [ts; 3],
                weights: Box::new(w),
            })
            .expect("post_feed");
        if ts == T + 300 {
            chain.send(&Tx::StartComboRound { round: a }).expect("start a");
            chain.send(&Tx::StartComboRound { round: b }).expect("start b");
        }
    }
    chain.send(&Tx::SettleComboRound { round: a }).expect("settle a");
    let feed = chain.feed_copy();
    let rounds = chain.combo_rounds().expect("rounds");
    let positions = chain.combo_positions().expect("positions");
    let m = combo_mirror(&feed, &rounds, &positions).expect("mirror");
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    let row = |k: Pubkey| m.rounds.iter().find(|r| r.address == k).expect("row").clone();
    let ca = chain.combo(&a).expect("a");
    assert_eq!(ca.end_value, expected_value(&m_a, T + 300, T + 600));
    let (ra, rb, rc) = (row(a), row(b), row(c));
    assert_eq!(
        (ra.status, ra.end_value, ra.final_return, ra.live),
        ("settled", Some(ca.end_value), Some(ca.final_return), Some((T + 600, ca.final_return)))
    );
    assert_eq!(
        (rb.status, rb.refund_only, rb.end_value, rb.final_return, rb.live),
        ("settled", true, None, Some(0), None)
    );
    assert_eq!(
        (rc.status, rc.end_value, rc.final_return, rc.live),
        ("open", None, None, None)
    );
    let hist: Vec<(i64, u64)> = m
        .history
        .iter()
        .filter(|(k, _, _)| *k == a)
        .map(|(_, t, v)| (*t, *v))
        .collect();
    assert_eq!(hist.len(), 6);
    assert_eq!(hist[0], (T + 300, INDEX_ONE));
    assert!(m.history.iter().all(|(k, _, _)| *k == a));
    let pos = |round: Pubkey| {
        m.positions
            .iter()
            .filter(|p| p.round == round)
            .map(|p| (p.side, p.matched, p.payout))
            .collect::<Vec<_>>()
    };
    let fr = ca.final_return;
    let mut pa = pos(a);
    pa.sort();
    assert_eq!(
        pa,
        vec![
            ("back", Some(2_000_000), Some(payout(2_000_000, index_math::Side::Back, fr).expect("p") + 1_000_000)),
            ("fade", Some(2_000_000), Some(payout(2_000_000, index_math::Side::Fade, fr).expect("p"))),
        ]
    );
    assert_eq!(pos(b), vec![("back", Some(0), Some(5_000_000))]);
    assert_eq!(pos(c), vec![("back", None, None)]);

    // A chain end value that the replay does not reproduce is reported.
    let bad: Vec<(Pubkey, ComboRound)> = rounds
        .iter()
        .map(|(k, r)| {
            let mut r = r.clone();
            if *k == a {
                r.end_value += 1;
            }
            (*k, r)
        })
        .collect();
    let m = combo_mirror(&feed, &bad, &positions).expect("mirror");
    assert_eq!(m.problems.len(), 1, "{:?}", m.problems);
    assert!(m.problems[0].contains("differs"), "{:?}", m.problems);
}

#[test]
fn combo_timing_is_checked() {
    assert!(ComboTiming::new(300, 300).is_ok());
    assert!(ComboTiming::new(1_200, 1_800).is_ok());
    for (secs, every, want) in [
        (240, 300, "ROUND_SECS 240"),
        (1_260, 600, "ROUND_SECS 1260"),
        (330, 600, "ROUND_SECS 330"),
        (600, 90, "ROUND_EVERY_SECS 90"),
        (600, 2_400, "ROUND_EVERY_SECS 2400"),
    ] {
        let err = ComboTiming::new(secs, every).unwrap_err();
        assert!(err.to_string().contains(want), "{secs}/{every}: {err}");
    }
    assert_eq!(
        ComboTiming::DEFAULT,
        ComboTiming {
            round_secs: 600,
            every_secs: 600
        }
    );
}

// ---------------------------------------------------------------- full flow

/// Universe slots 0..20 are traders 1..=20. Trader 20 is not in the snapshot
/// (left the active set); trader 21 is in the snapshot but not in the universe.
/// Traders 1-8 are long SOL, 9-15 short BTC, 16-19 long SOL and short BTC.
fn snapshot() -> Vec<TraderSnapshot> {
    (1..=21u8)
        .filter(|i| *i != 20)
        .map(|i| {
            let n = i64::from(i);
            let positions = match i {
                1..=8 => vec![pos("SOL", (20 - n) * 100, 2)],
                9..=15 => vec![pos("BTC", -n * 10, 4)],
                _ => vec![pos("SOL", n * 50, 2), pos("BTC", -n * 5, 4)],
            };
            TraderSnapshot {
                trader: pk(i),
                authority: None,
                gti_node: u32::from(i),
                equity_quote_lots: 10_000 * 1_000_000,
                collateral_quote_lots: 10_000 * 1_000_000,
                positions,
                spot: vec![],
                unpriced_spot_assets: vec![],
            }
        })
        .collect()
}

fn universe() -> Vec<Pubkey> {
    (1..=20u8).map(pk).collect()
}

fn owners() -> HashMap<Pubkey, Pubkey> {
    (1..=21u8).map(|i| (pk(i), owner(i))).collect()
}

/// Weights of every universe slot at `prices` (0 for a trader not in the snapshot).
fn slot_weights(prices: [u64; 3]) -> Vec<Weights> {
    let snap = snapshot();
    universe()
        .iter()
        .map(|u| {
            snap.iter()
                .find(|t| t.trader == *u)
                .map_or([0; 3], |t| weights_bps(t, prices).expect("w"))
        })
        .collect()
}

/// Independent replay: every step from `first_step` on was posted.
fn expected_value(members: &[u8], start: i64, end: i64) -> u64 {
    let mut v = INDEX_ONE;
    let mut t = start + 60;
    while t <= end {
        let w = slot_weights(prices_at(t - 120));
        let picked: Vec<Weights> = members.iter().map(|m| w[usize::from(*m)]).collect();
        let basket = basket_weights(&picked).expect("basket");
        let r = round_return(INDEX_ONE, v).expect("r");
        let applied = apply_limit(basket, r).expect("limit");
        let (a, b) = (prices_at(t - 60), prices_at(t));
        let rho = [0, 1, 2].map(|i| step_return(a[i], b[i]).expect("rho"));
        v = step_index(v, applied, rho).expect("step");
        t += 60;
    }
    v
}

struct Rig {
    clock: Arc<AtomicI64>,
    keeper: SubmitKeeper<FakePrices, OwnedTraders, FakeClock, Arc<FakeChain>>,
    chain: Arc<FakeChain>,
    auth_calls: Arc<AtomicUsize>,
}

async fn rig(start: i64, legacy: bool, store: Store) -> Rig {
    let clock = Arc::new(AtomicI64::new(start));
    let chain = Arc::new(FakeChain::new(clock.clone(), true));
    chain.set_universe(&universe());
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let traders = OwnedTraders {
        list: snapshot(),
        owners: owners(),
        auth_calls: auth_calls.clone(),
    };
    let prices = FakePrices(clock.clone());
    if legacy {
        let ensured = ensure_index(
            &prices,
            &FakeTraders(snapshot()),
            &OwnerFill(owners()),
            &chain,
            DEMO_INDEX,
        )
        .await
        .expect("ensure");
        assert!(matches!(ensured, keeper::submit::Ensured::Created { .. }));
    }
    let keeper = SubmitKeeper::new(
        prices,
        traders,
        FakeClock(clock.clone()),
        chain.clone(),
        store,
        SHORT,
        legacy.then_some(DEMO_INDEX),
        Some(COMBO_SHORT),
    );
    Rig {
        clock,
        keeper,
        chain,
        auth_calls,
    }
}

struct OwnerFill(HashMap<Pubkey, Pubkey>);

impl keeper::submit::AuthoritySource for OwnerFill {
    async fn fill(
        &self,
        mut traders: Vec<TraderSnapshot>,
        _prices: [u64; 3],
    ) -> Result<Vec<TraderSnapshot>, keeper::KeeperError> {
        for t in traders.iter_mut() {
            t.authority = self.0.get(&t.trader).copied();
        }
        Ok(traders)
    }
}

fn sent_pos(sent: &[(Tx, i64)], want: &Tx) -> usize {
    sent.iter()
        .position(|(t, _)| t == want)
        .unwrap_or_else(|| panic!("not sent: {want:?}"))
}

fn feed_pos(sent: &[(Tx, i64)], ts: i64) -> usize {
    sent.iter()
        .position(|(t, _)| matches!(t, Tx::PostFeed { step_ts, .. } if *step_ts == ts))
        .unwrap_or_else(|| panic!("no post_feed at {ts}"))
}

async fn get_json(db: &api::Db, uri: &str) -> serde_json::Value {
    let resp = api::router(db.clone())
        .oneshot(Request::get(uri).body(Body::empty()).expect("req"))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK, "{uri}");
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    serde_json::from_slice(&bytes).expect("json")
}

#[tokio::test]
async fn preset_and_user_rounds_are_opened_started_settled_and_mirrored() {
    let path =
        std::env::temp_dir().join(format!("keeper-combo-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut r = rig(T + 10, false, Store::open_file(&path, "keeper").expect("db")).await;

    // Steps T+60 .. T+240: feed posts, preset rounds for T+300 and T+600 open.
    let sum = r.keeper.run(Some(4)).await.expect("run");
    assert_eq!((sum.ok, sum.failed), (4, 0));
    let top5: Vec<u8> = vec![0, 1, 2, 3, 4];
    let target = T + 600;
    let top5_round = shadow_client::combo_round_pda(&top5, target).0;
    assert!(r.chain.combo(&top5_round).is_some(), "Top 5 at T+600 opened");
    let (user, house) = (owner(51), owner(50));
    r.chain.deposit_combo(top5_round, user, Side::Back, 10_000_000);
    r.chain.deposit_combo(top5_round, house, Side::Fade, 25_000_000);
    // A user-made combo, found by getProgramAccounts.
    let mine: Vec<u8> = vec![2, 5, 7, 9, 11];
    let my_round = r.chain.open_user_combo(&mine, target, 300, owner(60));
    r.chain.deposit_combo(my_round, owner(60), Side::Fade, 4_000_000);
    r.chain.deposit_combo(my_round, user, Side::Back, 4_000_000);

    // Steps T+300 .. T+900.
    let sum = r.keeper.run(Some(11)).await.expect("run");
    assert_eq!((sum.ok, sum.failed), (11, 0));

    let sent = r.chain.sent();
    // Legacy index off: no post_step, one post_feed per step.
    assert!(!sent.iter().any(|(t, _)| matches!(t, Tx::PostStep { .. })));
    for ts in (T + 60..=T + 900).step_by(60) {
        feed_pos(&sent, ts);
    }
    // Every preset round was opened at least one full period ahead.
    for (tx, at) in &sent {
        if let Tx::OpenComboRound { start_ts, .. } = tx {
            assert!(start_ts - at >= 15, "{tx:?} at {at}");
        }
    }
    let open_at = sent
        .iter()
        .find(|(t, _)| {
            matches!(t, Tx::OpenComboRound { members, start_ts, .. }
                if *members == top5 && *start_ts == target)
        })
        .map(|(_, at)| *at)
        .expect("opened");
    assert!(target - open_at >= 300, "opened at {open_at}");
    for round in [top5_round, my_round] {
        let start = sent_pos(&sent, &Tx::StartComboRound { round });
        let settle = sent_pos(&sent, &Tx::SettleComboRound { round });
        assert!(feed_pos(&sent, target) < start && start < feed_pos(&sent, target + 60));
        assert!(feed_pos(&sent, target + 300) < settle);
    }

    // On-chain result equals the independent replay.
    for (round, members) in [(top5_round, &top5), (my_round, &mine)] {
        let c = r.chain.combo(&round).expect("round");
        assert_eq!(c.status, RoundStatus::Settled);
        let want_v = expected_value(members, target, target + 300);
        assert_eq!(c.end_value, want_v, "{members:?}");
        assert_eq!(c.final_return, round_return(INDEX_ONE, want_v).expect("r"));
        assert_ne!(c.final_return, 0, "prices moved");
    }
    let fr = r.chain.combo(&top5_round).expect("round").final_return;

    // SQLite mirror.
    let s = &r.keeper.store;
    let (status, end_value, final_return, live_return, refund): (String, i64, i64, i64, i64) = s
        .conn()
        .query_row(
            "SELECT status, end_value, final_return, live_return, refund_only FROM combo_rounds \
             WHERE address = ?1",
            [top5_round.to_string()],
            |q| Ok((q.get(0)?, q.get(1)?, q.get(2)?, q.get(3)?, q.get(4)?)),
        )
        .expect("round row");
    assert_eq!((status.as_str(), final_return, live_return, refund), ("settled", fr, fr, 0));
    let hist: Vec<(i64, i64)> = s
        .conn()
        .prepare("SELECT ts, value FROM combo_history WHERE round = ?1 ORDER BY ts")
        .expect("prep")
        .query_map([top5_round.to_string()], |q| Ok((q.get(0)?, q.get(1)?)))
        .expect("q")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(hist.len(), 6, "{hist:?}");
    assert_eq!(hist[0], (target, INDEX_ONE as i64));
    assert_eq!(hist[5], (target + 300, end_value));
    for (i, (ts, v)) in hist.iter().enumerate().skip(1) {
        let partial = expected_value(&top5, target, *ts);
        assert_eq!((*ts, *v as u64), (target + 60 * i as i64, partial));
    }
    // Positions: matched by time priority, payout = matched payout + refund.
    let rows: Vec<(String, String, i64, i64)> = s
        .conn()
        .prepare(
            "SELECT owner, side, matched, payout FROM combo_positions WHERE round = ?1 \
             ORDER BY side",
        )
        .expect("prep")
        .query_map([top5_round.to_string()], |q| {
            Ok((q.get(0)?, q.get(1)?, q.get(2)?, q.get(3)?))
        })
        .expect("q")
        .collect::<Result<_, _>>()
        .expect("rows");
    let mh = matched_amount(0, 25_000_000, 10_000_000);
    assert_eq!(
        rows,
        vec![
            (
                user.to_string(),
                "back".to_string(),
                10_000_000,
                payout(10_000_000, index_math::Side::Back, fr).expect("p") as i64
            ),
            (
                house.to_string(),
                "fade".to_string(),
                mh as i64,
                (payout(mh, index_math::Side::Fade, fr).expect("p") + 25_000_000 - mh) as i64
            ),
        ]
    );
    // Universe: 20 rows with owners; trader 20 left the active set.
    assert_eq!(count(s, "SELECT COUNT(*) FROM universe"), 20);
    let (eq, w, auth): (Option<i64>, i64, String) = s
        .conn()
        .query_row(
            "SELECT equity, w_sol_bps + w_btc_bps + w_eth_bps, authority FROM universe WHERE slot = 19",
            [],
            |q| Ok((q.get(0)?, q.get(1)?, q.get(2)?)),
        )
        .expect("slot 19");
    assert_eq!((eq, w, auth), (None, 0, owner(20).to_string()));
    let w0 = slot_weights(prices_at(T + 900))[0];
    let got0: (i64, i64, i64) = s
        .conn()
        .query_row(
            "SELECT w_sol_bps, w_btc_bps, w_eth_bps FROM universe WHERE slot = 0",
            [],
            |q| Ok((q.get(0)?, q.get(1)?, q.get(2)?)),
        )
        .expect("slot 0");
    assert_eq!(got0, (i64::from(w0[0]), i64::from(w0[1]), i64::from(w0[2])));
    // Owners are read once per universe epoch.
    assert_eq!(r.auth_calls.load(Ordering::SeqCst), 1);
    // Trader rows for the single-trader pages, wallets for /stats.
    assert_eq!(count(s, "SELECT COUNT(DISTINCT trader) FROM trader_history"), 20);
    assert_eq!(count(s, "SELECT COUNT(*) FROM wallets"), 3);
    // The empty preset rounds at T+300 started refund-only.
    assert!(
        count(
            s,
            &format!(
                "SELECT COUNT(*) FROM combo_rounds WHERE start_ts = {} AND status = 'settled' \
                 AND refund_only = 1",
                T + 300
            )
        ) >= 3
    );

    // The API serves the keeper rows.
    let db = api::Db::new(api::open_file(&path).expect("api db"));
    let v = get_json(&db, &format!("/combos/{top5_round}")).await;
    assert_eq!(v["name"], "Top 5");
    assert_eq!(v["members"], serde_json::json!([0, 1, 2, 3, 4]));
    assert_eq!(v["final_return"], fr.to_string());
    let v = get_json(&db, &format!("/combos/{my_round}")).await;
    assert_eq!(v["name"], serde_json::Value::Null);
    let v = get_json(&db, "/universe").await;
    assert_eq!(v.as_array().map(Vec::len), Some(20));
    let v = get_json(&db, &format!("/combos/{top5_round}/history")).await;
    assert_eq!(v.as_array().map(Vec::len), Some(6));
    let v = get_json(&db, &format!("/positions/{user}")).await;
    assert_eq!(v.as_array().map(Vec::len), Some(2));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn a_rejected_post_feed_fails_the_step_but_rounds_still_run() {
    let mut r = rig(T + 10, false, Store::open_memory("keeper").expect("db")).await;
    r.chain.set_fail(|t| matches!(t, Tx::PostFeed { .. }));
    r.clock.store(T + 61, Ordering::SeqCst);
    let step = r.keeper.step(T + 60).await;
    assert!(!step.ok(), "{step:?}");
    assert!(
        step.failures.iter().any(|f| f.contains("fake-failed-sig")),
        "{step:?}"
    );
    assert!(matches!(step.post_feed, Some(Err(_))));
    // Preset opens still went out.
    assert!(r
        .chain
        .sent()
        .iter()
        .any(|(t, _)| matches!(t, Tx::OpenComboRound { .. })));
}

#[tokio::test]
async fn legacy_index_and_combos_run_in_the_same_step() {
    let mut r = rig(T + 10, true, Store::open_memory("keeper").expect("db")).await;
    let sum = r.keeper.run(Some(3)).await.expect("run");
    assert_eq!((sum.ok, sum.failed), (3, 0));
    let sent = r.chain.sent();
    for ts in [T + 60, T + 120, T + 180] {
        feed_pos(&sent, ts);
        assert!(sent
            .iter()
            .any(|(t, _)| matches!(t, Tx::PostStep { step_ts, .. } if *step_ts == ts)));
    }
    let s = &r.keeper.store;
    assert_eq!(count(s, "SELECT COUNT(*) FROM index_history"), 3);
    assert_eq!(count(s, "SELECT COUNT(*) FROM universe"), 20);
    // Trader rows are written once per step.
    assert_eq!(count(s, "SELECT COUNT(*) FROM trader_history"), 3 * 20);
}

#[tokio::test]
async fn a_round_the_feed_cannot_replay_is_expired() {
    let mut r = rig(T + 10, false, Store::open_memory("keeper").expect("db")).await;
    let mine: Vec<u8> = vec![1, 3, 5, 7, 9];
    let round = r.chain.open_user_combo(&mine, T + 300, 300, owner(60));
    r.chain.deposit_combo(round, owner(60), Side::Back, 1_000_000);
    r.chain.deposit_combo(round, owner(61), Side::Fade, 1_000_000);
    assert_eq!(r.keeper.run(Some(5)).await.expect("run").failed, 0);
    assert_eq!(r.chain.combo(&round).expect("r").status, RoundStatus::Live);
    // The keeper is down for 30 min: the ring passes start_ts - 2 steps.
    r.clock.store(T + 300 + 1_860, Ordering::SeqCst);
    assert_eq!(r.keeper.run(Some(1)).await.expect("run").failed, 0);
    let c = r.chain.combo(&round).expect("r");
    assert_eq!((c.status, c.refund_only), (RoundStatus::Settled, true));
    assert!(r
        .chain
        .sent()
        .iter()
        .any(|(t, _)| *t == Tx::ExpireComboRound { round }));
    let (status, refund): (String, i64) = r
        .keeper
        .store
        .conn()
        .query_row(
            "SELECT status, refund_only FROM combo_rounds WHERE address = ?1",
            [round.to_string()],
            |q| Ok((q.get(0)?, q.get(1)?)),
        )
        .expect("row");
    assert_eq!((status.as_str(), refund), ("settled", 1));
    // Both sides were matched at start; after expiry nothing is matched and
    // each position gets its full deposit back.
    let rows: Vec<(i64, i64, i64)> = r
        .keeper
        .store
        .conn()
        .prepare("SELECT amount, matched, payout FROM combo_positions WHERE round = ?1")
        .expect("prep")
        .query_map([round.to_string()], |q| Ok((q.get(0)?, q.get(1)?, q.get(2)?)))
        .expect("q")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(rows, vec![(1_000_000, 0, 1_000_000); 2]);
}

#[tokio::test]
async fn a_missing_feed_fails_the_combo_step() {
    let clock = Arc::new(AtomicI64::new(T + 61));
    let chain = Arc::new(FakeChain::new(clock.clone(), true));
    let mut keeper = SubmitKeeper::new(
        FakePrices(clock.clone()),
        OwnedTraders {
            list: snapshot(),
            owners: owners(),
            auth_calls: Arc::new(AtomicUsize::new(0)),
        },
        FakeClock(clock.clone()),
        chain.clone(),
        Store::open_memory("keeper").expect("db"),
        SHORT,
        None,
        Some(COMBO_SHORT),
    );
    let step = keeper.step(T + 60).await;
    assert!(!step.ok());
    assert!(
        step.failures.iter().any(|f| f.contains("set-universe")),
        "{step:?}"
    );
    assert!(chain.sent().is_empty());
}

/// Every 5-of-20 member set in lexicographic order.
fn five_of_twenty() -> impl Iterator<Item = Vec<u8>> {
    (0u8..20).flat_map(|a| {
        (a + 1..20).flat_map(move |b| {
            (b + 1..20).flat_map(move |c| {
                (c + 1..20)
                    .flat_map(move |d| (d + 1..20).map(move |e| vec![a, b, c, d, e]))
            })
        })
    })
}

/// Review F1: anyone can open empty combo rounds (no deposit, rent only). Their
/// start calls must not delay the next `post_feed`; a delay turns the steps of
/// every Live round into gaps, and a long one lets the ring pass (refund-only).
#[tokio::test]
async fn empty_spam_rounds_cannot_delay_the_feed() {
    let mut r = rig(T + 10, false, Store::open_memory("keeper").expect("db")).await;
    let mine: Vec<u8> = vec![1, 3, 5, 7, 9];
    let round = r.chain.open_user_combo(&mine, T + 300, 300, owner(60));
    r.chain.deposit_combo(round, owner(60), Side::Back, 1_000_000);
    r.chain.deposit_combo(round, owner(61), Side::Fade, 1_000_000);
    // 150 empty rounds, all due at T+420, inside the Live round.
    let spam: Vec<Pubkey> = five_of_twenty()
        .filter(|m| *m != mine)
        .take(150)
        .map(|m| r.chain.open_user_combo(&m, T + 420, 300, owner(70)))
        .collect();
    // Each transaction takes 2 s to confirm: 150 starts in a row take 300 s.
    r.chain.send_secs.store(2, Ordering::SeqCst);

    // Steps T+60 .. T+1200.
    let sum = r.keeper.run(Some(20)).await.expect("run");
    assert_eq!(sum.failed, 0, "{sum:?}");
    let sent = r.chain.sent();
    for ts in (T + 60..=T + 1200).step_by(60) {
        feed_pos(&sent, ts);
    }
    // Every post_feed confirmed within the first 40 s of its step.
    for (tx, at) in &sent {
        if let Tx::PostFeed { step_ts, .. } = tx {
            assert!(at - step_ts < 40, "post_feed {step_ts} at {at}");
        }
    }
    // The funded round settled on a full, gap-free replay.
    let c = r.chain.combo(&round).expect("round");
    assert_eq!((c.status, c.refund_only), (RoundStatus::Settled, false));
    assert_eq!(c.end_value, expected_value(&mine, T + 300, T + 600));
    // The empty rounds were still started (refund-only) over later steps.
    for k in &spam {
        let c = r.chain.combo(k).expect("spam round");
        assert_eq!((c.status, c.refund_only), (RoundStatus::Settled, true), "{k}");
    }
    // Preset rounds kept opening during the spam.
    let top5_late = shadow_client::combo_round_pda(&[0, 1, 2, 3, 4], T + 900).0;
    assert!(r.chain.combo(&top5_late).is_some(), "Top 5 at T+900 opened");
}
