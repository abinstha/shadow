//! `--submit` tests against an in-memory fake chain. No network.
//!
//! The fake chain runs the program's own rule functions (`shadow::rules`) on
//! host copies of the accounts, the same functions the deployed handlers call.
//! Expected values (members, round returns, payouts) are recomputed here from
//! `phoenix-reader` and `index-math`, not through the keeper.

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use common::*;
use index_math::{matched_amount, payout, round_return};
use keeper::chain::{send_with_retry, Attempt, Chain, Tx, TxError, MAX_SEND_ATTEMPTS};
use keeper::submit::{
    ensure_index, plan_round_ops, AuthoritySource, Ensured, RoundOp, SubmitKeeper, DEMO_INDEX,
};
use keeper::{KeeperError, Store};
use phoenix_reader::{net_exposure_bps, weights_bps, TraderSnapshot};
use shadow::state::{IndexAccount, Round, RoundSlot, RoundStatus, Side};
use solana_pubkey::Pubkey;

/// Owners by trader; a trader not in the map has no owner (an error if ranked).
struct FakeAuthorities(HashMap<Pubkey, Pubkey>);

impl AuthoritySource for FakeAuthorities {
    async fn fill(
        &self,
        mut traders: Vec<TraderSnapshot>,
        _prices: [u64; 3],
    ) -> Result<Vec<TraderSnapshot>, KeeperError> {
        for t in traders.iter_mut() {
            t.authority = self.0.get(&t.trader).copied();
        }
        Ok(traders)
    }
}


/// 14 traders, trader i has $(i × 1,000) equity, (15 − i) × 10 SOL long and a
/// short of i × 0.01 BTC. Trader 14 has $500 equity (below the $1,000 floor).
/// Trader 13 is flat (below the 100 bps floor).
fn fourteen() -> Vec<TraderSnapshot> {
    (1..=14u8)
        .map(|i| {
            let n = i64::from(i);
            let equity = if i == 14 { 500 } else { n * 1_000 };
            let positions = if i == 13 {
                vec![]
            } else {
                vec![pos("SOL", (15 - n) * 10 * 100, 2), pos("BTC", -n * 100, 4)]
            };
            TraderSnapshot {
                trader: pk(i),
                authority: None,
                gti_node: u32::from(i),
                equity_quote_lots: equity * 1_000_000,
                collateral_quote_lots: equity * 1_000_000,
                positions,
                spot: vec![],
                unpriced_spot_assets: vec![],
            }
        })
        .collect()
}

/// Every trader has its own owner, except traders 1 and 2 (same owner).
fn owners() -> HashMap<Pubkey, Pubkey> {
    (1..=14u8)
        .map(|i| (pk(i), if i == 2 { owner(1) } else { owner(i) }))
        .collect()
}

/// Independent top 10: sort by Σ|w| (ties by pubkey), keep one per owner.
fn expected_members(prices: [u64; 3]) -> Vec<Pubkey> {
    let own = owners();
    let mut c: Vec<(i64, Pubkey)> = fourteen()
        .iter()
        .filter(|t| t.equity_quote_lots >= 1_000_000_000)
        .map(|t| {
            (
                net_exposure_bps(&weights_bps(t, prices).expect("w")),
                t.trader,
            )
        })
        .filter(|(e, _)| *e >= 100)
        .collect();
    c.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.to_bytes().cmp(&b.1.to_bytes())));
    let mut seen = std::collections::HashSet::new();
    c.into_iter()
        .filter(|(_, t)| seen.insert(own[t]))
        .map(|(_, t)| t)
        .take(10)
        .collect()
}

struct Rig {
    clock: Arc<AtomicI64>,
    keeper: SubmitKeeper<FakePrices, FakeTraders, FakeClock, Arc<FakeChain>>,
    chain: Arc<FakeChain>,
}

async fn rig(start: i64) -> Rig {
    let clock = Arc::new(AtomicI64::new(start));
    let chain = Arc::new(FakeChain::new(clock.clone(), true));
    let prices = FakePrices(clock.clone());
    let traders = FakeTraders(fourteen());
    let ensured = ensure_index(
        &prices,
        &traders,
        &FakeAuthorities(owners()),
        &chain,
        DEMO_INDEX,
    )
    .await
    .expect("ensure");
    assert!(matches!(ensured, Ensured::Created { .. }));
    // Index-1 flow only (KEEPER_LEGACY_INDEX=1 without combos).
    let keeper = SubmitKeeper::new(
        prices,
        traders,
        FakeClock(clock.clone()),
        chain.clone(),
        Store::open_memory("keeper").expect("db"),
        SHORT,
        Some(DEMO_INDEX),
        None,
    );
    Rig {
        clock,
        keeper,
        chain,
    }
}

fn history(store: &Store) -> HashMap<i64, u64> {
    let mut st = store
        .conn()
        .prepare("SELECT ts, value FROM index_history WHERE index_id = ?1")
        .expect("prep");
    st.query_map([DEMO_INDEX.slug], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u64))
    })
    .expect("q")
    .collect::<Result<_, _>>()
    .expect("rows")
}

// ---------------------------------------------------------------- plan_round_ops

fn slot(start: i64, end: i64, has_start: u8, has_end: u8) -> RoundSlot {
    RoundSlot {
        start_ts: start,
        end_ts: end,
        start_value: 1_000_000_000,
        end_value: 1_000_000_000,
        used: 1,
        has_start,
        has_end,
        _pad: [0; 5],
    }
}

fn round(start: i64, end: i64, status: RoundStatus, back: u64, fade: u64) -> Round {
    let mut r = Round::new(Pubkey::default(), start, end, 0);
    r.status = status;
    r.back_total = back;
    r.fade_total = fade;
    r
}

#[test]
fn opens_the_next_two_boundaries_so_the_next_round_is_a_full_period_ahead() {
    let ix = IndexAccount::fresh(1, 0);
    let ops = plan_round_ops(&ix, &[], T + 5, SHORT).expect("plan");
    assert_eq!(
        ops,
        vec![
            RoundOp::Open {
                start_ts: T + 300,
                duration_secs: 300
            },
            RoundOp::Open {
                start_ts: T + 600,
                duration_secs: 300
            },
        ]
    );
    // An existing round is not opened again.
    let mut ix = IndexAccount::fresh(1, 0);
    ix.rounds[0] = slot(T + 300, T + 600, 0, 0);
    let r = round(T + 300, T + 600, RoundStatus::Open, 0, 0);
    let ops = plan_round_ops(&ix, &[r], T + 5, SHORT).expect("plan");
    assert_eq!(
        ops,
        vec![RoundOp::Open {
            start_ts: T + 600,
            duration_secs: 300
        }]
    );
}

#[test]
fn a_boundary_too_close_to_now_is_skipped() {
    let ix = IndexAccount::fresh(1, 0);
    // 5 s before T + 300: the transaction could land after start_ts.
    let ops = plan_round_ops(&ix, &[], T + 295, SHORT).expect("plan");
    assert_eq!(
        ops,
        vec![RoundOp::Open {
            start_ts: T + 600,
            duration_secs: 300
        }]
    );
}

#[test]
fn start_settle_and_expire_follow_the_captured_values() {
    let now = T + 601;
    let mut ix = IndexAccount::fresh(1, 0);
    ix.last_step_ts = T + 600;
    // Started value captured, both sides funded: start.
    ix.rounds[0] = slot(T + 600, T + 900, 1, 0);
    // Live with end captured: settle.
    ix.rounds[1] = slot(T + 300, T + 600, 1, 1);
    // Open, value not captured, one side empty: start (refund-only path).
    ix.rounds[2] = slot(T + 540, T + 840, 0, 0);
    // Open, value not captured, both sides funded: wait.
    ix.rounds[3] = slot(T + 580, T + 880, 0, 0);
    let rounds = [
        round(T + 600, T + 900, RoundStatus::Open, 5, 5),
        round(T + 300, T + 600, RoundStatus::Live, 5, 5),
        round(T + 540, T + 840, RoundStatus::Open, 5, 0),
        round(T + 580, T + 880, RoundStatus::Open, 5, 5),
        round(T, T + 300, RoundStatus::Settled, 5, 5),
    ];
    let ops = plan_round_ops(&ix, &rounds, now, SHORT).expect("plan");
    assert_eq!(
        &ops[..3],
        &[
            RoundOp::Settle { start_ts: T + 300 },
            RoundOp::Start { start_ts: T + 540 },
            RoundOp::Start { start_ts: T + 600 },
        ]
    );

    // A day later with nothing captured: expire both kinds.
    let mut ix = IndexAccount::fresh(1, 0);
    ix.rounds[0] = slot(T + 300, T + 600, 0, 0);
    ix.rounds[1] = slot(T + 600, T + 900, 1, 0);
    let rounds = [
        round(T + 300, T + 600, RoundStatus::Open, 5, 5),
        round(T + 600, T + 900, RoundStatus::Live, 5, 5),
    ];
    let ops = plan_round_ops(&ix, &rounds, T + 900 + 86_400, SHORT).expect("plan");
    assert_eq!(
        &ops[..2],
        &[
            RoundOp::Expire { start_ts: T + 300 },
            RoundOp::Expire { start_ts: T + 600 },
        ]
    );
    // One second before the deadline: no expiry yet.
    let ops = plan_round_ops(&ix, &rounds, T + 300 + 86_399, SHORT).expect("plan");
    assert!(
        !ops.iter().any(|o| matches!(o, RoundOp::Expire { .. })),
        "{ops:?}"
    );
}

#[test]
fn an_open_or_live_round_without_a_slot_is_an_error() {
    let ix = IndexAccount::fresh(1, 0);
    let rounds = [round(T + 300, T + 600, RoundStatus::Live, 5, 5)];
    let err = plan_round_ops(&ix, &rounds, T + 601, SHORT).unwrap_err();
    assert!(err.to_string().contains("no slot"), "{err}");
}

// ---------------------------------------------------------------- ensure_index

#[tokio::test]
async fn ensure_index_creates_the_top10_by_net_exposure_once() {
    let clock = Arc::new(AtomicI64::new(T + 10));
    let chain = FakeChain::new(clock.clone(), true);
    let prices = FakePrices(clock.clone());
    let traders = FakeTraders(fourteen());
    let auth = FakeAuthorities(owners());
    let got = ensure_index(&prices, &traders, &auth, &chain, DEMO_INDEX)
        .await
        .expect("create");
    let Ensured::Created { signature, members } = got else {
        panic!("expected a create")
    };
    assert_eq!(signature, "sig0");
    let want = expected_members(prices_at(T));
    assert_eq!(want.len(), 10);
    // Trader 2 shares an owner with trader 1 and is dropped; 13 (flat) and
    // 14 (small) are filtered.
    assert!(!want.contains(&pk(13)) && !want.contains(&pk(14)));
    assert_eq!(
        members.iter().map(|m| m.trader).collect::<Vec<_>>(),
        want,
        "members"
    );
    let ix = chain
        .index(DEMO_INDEX.chain_id)
        .expect("read")
        .expect("index");
    assert_eq!(ix.members(), &want[..]);

    // Second start: the index exists, nothing is sent, members stay.
    let again = ensure_index(&prices, &traders, &auth, &chain, DEMO_INDEX)
        .await
        .expect("exists");
    assert!(matches!(again, Ensured::Exists));
    assert_eq!(chain.sent().len(), 1);
}

#[tokio::test]
async fn ensure_index_needs_the_admin_key_and_ten_ranked_traders() {
    let clock = Arc::new(AtomicI64::new(T + 10));
    let prices = FakePrices(clock.clone());
    let chain = FakeChain::new(clock.clone(), false);
    let err = ensure_index(
        &prices,
        &FakeTraders(fourteen()),
        &FakeAuthorities(owners()),
        &chain,
        DEMO_INDEX,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("KEEPER_ADMIN_KEYPAIR"), "{err}");

    let chain = FakeChain::new(clock.clone(), true);
    let few: Vec<TraderSnapshot> = fourteen().into_iter().take(9).collect();
    let err = ensure_index(
        &prices,
        &FakeTraders(few),
        &FakeAuthorities(owners()),
        &chain,
        DEMO_INDEX,
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("ranked 8 traders, need 10"),
        "{err}"
    );
    assert!(chain.sent().is_empty());

    // A ranked trader without an owner is an error, never skipped.
    let mut own = owners();
    own.remove(&pk(1));
    let err = ensure_index(
        &prices,
        &FakeTraders(fourteen()),
        &FakeAuthorities(own),
        &chain,
        DEMO_INDEX,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("no authority"), "{err}");
}

// ---------------------------------------------------------------- full round

#[tokio::test]
async fn a_short_round_is_opened_ahead_started_settled_and_mirrored() {
    let mut r = rig(T + 10).await;
    let house = owner(50);
    let user = owner(51);

    // Steps T+60 .. T+240: the next two rounds open.
    let sum = r.keeper.run(Some(4)).await.expect("run");
    assert_eq!((sum.ok, sum.failed), (4, 0));
    // Deposit both sides into the round that opened a full period ahead.
    let target = T + 600;
    r.chain.deposit(1, target, user, Side::Back, 10_000_000);
    r.chain.deposit(1, target, house, Side::Fade, 25_000_000);

    // Steps T+300 .. T+900.
    let sum = r.keeper.run(Some(11)).await.expect("run");
    assert_eq!((sum.ok, sum.failed), (11, 0));

    let sent = r.chain.sent();
    let at = |want: &Tx| sent.iter().find(|(t, _)| t == want).map(|(_, ts)| *ts);
    // Opened at least one full period before it starts.
    let opened = at(&Tx::OpenRound {
        index_id: 1,
        start_ts: target,
        duration_secs: 300,
    })
    .expect("opened");
    assert!(target - opened >= 300, "opened at {opened}");
    // start_round right after the post_step at start_ts; settle after end_ts.
    let pos = |want: &Tx| sent.iter().position(|(t, _)| t == want).expect("sent");
    let step_at = |ts: i64| {
        sent.iter()
            .position(|(t, _)| matches!(t, Tx::PostStep { step_ts, .. } if *step_ts == ts))
            .expect("step")
    };
    let start = pos(&Tx::StartRound {
        index_id: 1,
        start_ts: target,
    });
    let settle = pos(&Tx::SettleRound {
        index_id: 1,
        start_ts: target,
    });
    assert!(step_at(target) < start && start < step_at(target + 60));
    assert!(step_at(target + 300) < settle);
    // The empty round at T+300 starts refund-only (frees its slot).
    pos(&Tx::StartRound {
        index_id: 1,
        start_ts: T + 300,
    });

    // DB mirrors the chain.
    let s = &r.keeper.store;
    let hist = history(s);
    for ts in (T + 60..=T + 900).step_by(60) {
        assert!(hist.contains_key(&ts), "history at {ts}");
    }
    let (status, sv, fr, back, fade, matched): (String, i64, i64, i64, i64, i64) = s
        .conn()
        .query_row(
            "SELECT status, start_value, final_return, back_total, fade_total, matched_total \
             FROM rounds WHERE index_id = ?1 AND round_id = ?2",
            rusqlite::params![DEMO_INDEX.slug, target],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .expect("round row");
    assert_eq!(status, "settled");
    assert_eq!(sv as u64, hist[&target]);
    let want_r = round_return(hist[&target], hist[&(target + 300)]).expect("r");
    assert_eq!(fr, want_r);
    assert_ne!(fr, 0, "prices moved, so the round return is not zero");
    assert_eq!((back, fade, matched), (10_000_000, 25_000_000, 10_000_000));

    // Positions: matched by time priority, payout = matched payout + refund.
    let (m_user, p_user): (i64, i64) = s
        .conn()
        .query_row(
            "SELECT matched, payout FROM positions WHERE owner = ?1",
            [user.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("user row");
    assert_eq!(m_user, 10_000_000);
    assert_eq!(
        p_user as u64,
        payout(10_000_000, index_math::Side::Back, want_r).expect("p")
    );
    let (m_house, p_house): (i64, i64) = s
        .conn()
        .query_row(
            "SELECT matched, payout FROM positions WHERE owner = ?1",
            [house.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("house row");
    let mh = matched_amount(0, 25_000_000, 10_000_000);
    assert_eq!(m_house as u64, mh);
    assert_eq!(
        p_house as u64,
        payout(mh, index_math::Side::Fade, want_r).expect("p") + (25_000_000 - mh)
    );
    assert_eq!(count(s, "SELECT COUNT(*) FROM wallets"), 2);
    // The refund-only round is settled with return 0 and no start value.
    let (st2, sv2, fr2): (String, Option<i64>, i64) = s
        .conn()
        .query_row(
            "SELECT status, start_value, final_return FROM rounds WHERE index_id = ?1 AND round_id = ?2",
            rusqlite::params![DEMO_INDEX.slug, T + 300],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("refund round");
    assert_eq!((st2.as_str(), sv2, fr2), ("settled", None, 0));
    // Members and trader rows.
    assert_eq!(
        count(
            s,
            "SELECT COUNT(*) FROM index_members WHERE index_id = 'top10-phoenix'"
        ),
        10
    );
    assert_eq!(
        count(s, "SELECT COUNT(DISTINCT trader) FROM trader_history"),
        14
    );
    let (v, last): (i64, i64) = s
        .conn()
        .query_row(
            "SELECT value, last_step_ts FROM indexes WHERE id = 'top10-phoenix'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("index row");
    let chain_ix = r.chain.index(1).expect("read").expect("ix");
    assert_eq!((v as u64, last), (chain_ix.value, chain_ix.last_step_ts));
}

// ---------------------------------------------------------------- failures

#[tokio::test]
async fn a_rejected_post_step_fails_the_step_and_writes_no_value() {
    let mut r = rig(T + 10).await;
    assert_eq!(r.keeper.run(Some(2)).await.expect("run").failed, 0);
    r.chain
        .set_fail(|t| matches!(t, Tx::PostStep { step_ts, .. } if *step_ts == T + 180));
    r.clock.store(T + 181, Ordering::SeqCst);
    let step = r.keeper.step(T + 180).await;
    assert!(!step.ok(), "{step:?}");
    assert!(step.post_step.is_err());
    assert!(
        step.failures.iter().any(|f| f.contains("fake-failed-sig")),
        "{step:?}"
    );
    let hist = history(&r.keeper.store);
    assert!(!hist.contains_key(&(T + 180)));
    let last: i64 = r
        .keeper
        .store
        .conn()
        .query_row(
            "SELECT last_step_ts FROM indexes WHERE id = 'top10-phoenix'",
            [],
            |r| r.get(0),
        )
        .expect("row");
    assert_eq!(last, T + 120);
    // The next step goes on (a gap for the program).
    r.chain.set_fail(|_| false);
    r.clock.store(T + 240, Ordering::SeqCst);
    let sum = r.keeper.run(Some(1)).await.expect("run");
    assert_eq!((sum.ok, sum.failed), (1, 0));
}

#[tokio::test]
async fn a_rejected_round_op_fails_the_step_but_the_post_step_is_mirrored() {
    let mut r = rig(T + 10).await;
    r.chain.set_fail(|t| matches!(t, Tx::OpenRound { .. }));
    r.clock.store(T + 61, Ordering::SeqCst);
    let step = r.keeper.step(T + 60).await;
    assert!(step.post_step.is_ok());
    assert!(!step.ok());
    assert_eq!(step.failures.len(), 2, "{step:?}");
    assert!(history(&r.keeper.store).contains_key(&(T + 60)));
}

#[tokio::test]
async fn a_step_ahead_of_the_cluster_clock_is_not_sent() {
    let mut r = rig(T + 10).await;
    // The keeper's clock is at the boundary but the fake cluster never reaches
    // it: the fake sleep moves the shared clock only up to ts + 1, so set a
    // step far ahead.
    r.clock.store(T + 61, Ordering::SeqCst);
    let step = r.keeper.step(T + 3_600).await;
    assert!(!step.ok());
    assert!(
        step.failures.iter().any(|f| f.contains("cluster clock")),
        "{step:?}"
    );
    assert!(!r
        .chain
        .sent()
        .iter()
        .any(|(t, _)| matches!(t, Tx::PostStep { .. })));
}

// ---------------------------------------------------------------- retries

#[test]
fn retry_is_bounded_and_only_for_unlanded_transactions() {
    let mut calls = 0;
    let got = send_with_retry("post_step", |_| {
        calls += 1;
        if calls < 3 {
            Attempt::NotLanded {
                sig: format!("s{calls}"),
                detail: "blockhash expired".into(),
            }
        } else {
            Attempt::Confirmed(format!("s{calls}"))
        }
    });
    assert_eq!(got.expect("third try"), "s3");
    assert_eq!(calls, 3);

    let mut calls = 0;
    let err = send_with_retry("post_step", |_| {
        calls += 1;
        Attempt::NotLanded {
            sig: format!("s{calls}"),
            detail: "timeout".into(),
        }
    })
    .unwrap_err();
    assert_eq!(calls, MAX_SEND_ATTEMPTS);
    assert!(
        matches!(&err, TxError::NotLanded { attempts, sig, .. } if *attempts == MAX_SEND_ATTEMPTS && sig == "s3"),
        "{err}"
    );

    // A program error is final: no retry.
    let mut calls = 0;
    let err = send_with_retry("open_round", |_| {
        calls += 1;
        Attempt::Rejected {
            sig: "s1".into(),
            detail: "custom program error 6003".into(),
        }
    })
    .unwrap_err();
    assert_eq!(calls, 1);
    assert!(err.to_string().contains("s1"), "{err}");
}
