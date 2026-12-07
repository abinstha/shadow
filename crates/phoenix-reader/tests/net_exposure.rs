//! "Top 10 Phoenix traders" ranking on the saved mainnet fixture (slot
//! 477678441). `fixtures/mainnet/traders` holds the trader account of every
//! fixture trader with equity >= $1,000 (59), so every owner is known.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use phoenix_reader::{
    authority_from_trader_account, decode_snapshot, load_fixture, net_exposure_bps,
    net_exposure_candidates, phoenix_mark_prices_1e8, rank_top_by_net_exposure, ExposureFilter,
    ReaderError, Snapshot, TraderSnapshot, PHOENIX_PROGRAM_ID,
};
use solana_pubkey::Pubkey;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/mainnet")
}

fn key(s: &str) -> Pubkey {
    s.parse().expect("valid pubkey")
}

/// Fixture snapshot with `authority` filled from the saved trader accounts
/// (decoded and PDA-checked, not read from the CSV text).
fn snapshot_with_authorities() -> Snapshot {
    let dir = fixture_dir();
    let mut snap = decode_snapshot(&load_fixture(&dir).expect("fixture")).expect("decode");
    let csv = std::fs::read_to_string(dir.join("traders/authorities.csv")).expect("csv");
    for line in csv.lines() {
        let (trader, _) = line.split_once(',').expect("two columns");
        let trader = key(trader);
        let data = std::fs::read(dir.join(format!("traders/{trader}.bin"))).expect("bytes");
        let authority =
            authority_from_trader_account(&trader, &data, &PHOENIX_PROGRAM_ID).expect("authority");
        let t = snap
            .traders
            .iter_mut()
            .find(|t| t.trader == trader)
            .expect("trader in snapshot");
        t.authority = Some(authority);
    }
    snap
}

const SP1N: &str = "sp1nLqqjVZ1kTusFjJmHp1xHDpH6M4F7KXCr1iJ3xpX";

#[test]
fn fixture_covers_every_trader_with_1000_usd_equity() {
    let snap = snapshot_with_authorities();
    let rich: Vec<&TraderSnapshot> = snap
        .traders
        .iter()
        .filter(|t| t.equity_quote_lots >= 1_000_000_000)
        .collect();
    assert_eq!(rich.len(), 59);
    assert!(rich.iter().all(|t| t.authority.is_some()));
    // authorities.csv rows 2 and 5 share owner sp1nLqq…; it owns 15 of the 59.
    let sp1n = rich
        .iter()
        .filter(|t| t.authority == Some(key(SP1N)))
        .count();
    assert_eq!(sp1n, 15);
}

#[test]
fn demo_top10_golden() {
    let snap = snapshot_with_authorities();
    let prices = phoenix_mark_prices_1e8(&snap).expect("prices");
    let top =
        rank_top_by_net_exposure(&snap.traders, prices, ExposureFilter::DEMO, 10).expect("rank");
    let got: Vec<(String, [i32; 3], i64)> = top
        .iter()
        .map(|m| (m.trader.trader.to_string(), m.weights, m.net_exposure_bps))
        .collect();
    let want: Vec<(String, [i32; 3], i64)> = [
        (
            "Bywnpv3v5xYNJmJ7nENuy6L6zhQokRMDq75JZjxsvvL6",
            [0, -101_076, 0],
            101_076,
        ),
        (
            "9jutoq2dDdEfCigxmXty9HMBaNHPHSpqCsLTgQ8i5rjb",
            [60_400, 0, 0],
            60_400,
        ),
        (
            "GHZFmoQYYFeA8XBpTAvKJGqrmavh1vZAHwC13zp46yZL",
            [23_761, 34_684, 0],
            58_445,
        ),
        (
            "RdwgJiyHo3V1eKWaX9GhUKQGG9v4xSjdRSgGTEfCcxq",
            [0, 36_800, 0],
            36_800,
        ),
        (
            "62cP5JzegWN1Z5mjVu99yHC2gFuF5V75jDDgE6yaHBjX",
            [-36_074, 0, 0],
            36_074,
        ),
        (
            "FfJbirSohDVenmsjymd4uPL2KsmRGqQ4TN74PeztDtTJ",
            [0, 0, -30_205],
            30_205,
        ),
        (
            "8NNRHUZLtE12KADBcEbvVA2GFWwFJV5J1zB33gCRwQUB",
            [29_055, 0, 0],
            29_055,
        ),
        (
            "GqjqzL7aJge91cd879x8UxWVyrKuc6989367zExj6XjH",
            [0, 28_774, 0],
            28_774,
        ),
        (
            "AWdHM4ErfjWqFmHfGuiVYeRef25Jozstv87VPSJQHdWa",
            [0, 19_169, 0],
            19_169,
        ),
        (
            "CQ7z7M3fDUfxBRtt8oggQEbse9KbQkzssyL7zrLzjJuP",
            [6_216, 11_615, 0],
            17_831,
        ),
    ]
    .iter()
    .map(|(t, w, g)| (t.to_string(), *w, *g))
    .collect();
    assert_eq!(got, want);
    for m in &top {
        assert_eq!(Some(m.authority), m.trader.authority);
        assert_eq!(net_exposure_bps(&m.weights), m.net_exposure_bps);
    }
}

#[test]
fn near_flat_and_small_accounts_are_excluded() {
    let snap = snapshot_with_authorities();
    let prices = phoenix_mark_prices_1e8(&snap).expect("prices");
    let all = rank_top_by_net_exposure(&snap.traders, prices, ExposureFilter::DEMO, usize::MAX)
        .expect("rank");
    // 24 traders have equity >= $1,000 and >= 100 bps; all have distinct owners.
    assert_eq!(all.len(), 24);
    let members: HashSet<Pubkey> = all.iter().map(|m| m.trader.trader).collect();
    assert!(all
        .iter()
        .all(|m| m.trader.equity_quote_lots >= 1_000_000_000));
    assert!(all.iter().all(|m| m.net_exposure_bps >= 100));
    // $15.69 equity at 8.2x: would rank 2nd without the equity floor.
    let tiny = key("HErP8nsoXcJ1zuW14YYQtgdPinpPqTCR6M2UMnGgJTUP");
    assert!(!members.contains(&tiny));
    // $1,000+ equity but flat in SOL/BTC/ETH (same owner as DUGirck…).
    let flat = key("9Cxsw2eYt1qJ3NWQRSM38nf1qQ3refySGXQpEaC4LcDQ");
    assert!(!members.contains(&flat));
    // Raising the exposure floor to 531 bps drops 4UN4… (530 bps, $5.6M equity).
    let whale = key("4UN4drzCiMXG6MjvxXfM5AmUTHP5vTw6F9KG1r5i4Pwc");
    assert!(members.contains(&whale));
    let stricter = ExposureFilter {
        min_net_exposure_bps: 531,
        ..ExposureFilter::DEMO
    };
    let fewer =
        rank_top_by_net_exposure(&snap.traders, prices, stricter, usize::MAX).expect("rank");
    assert_eq!(fewer.len(), 22); // 4UN4… (530) and Bw9H… (365) drop.
    assert!(fewer.iter().all(|m| m.trader.trader != whale));
}

#[test]
fn duplicate_owners_are_removed() {
    let snap = snapshot_with_authorities();
    let prices = phoenix_mark_prices_1e8(&snap).expect("prices");
    // Keep flat accounts, so all 59 traders with >= $1,000 are candidates.
    let keep_flat = ExposureFilter {
        min_net_exposure_bps: 0,
        ..ExposureFilter::DEMO
    };
    let candidates = net_exposure_candidates(&snap.traders, prices, keep_flat).expect("cands");
    assert_eq!(candidates.len(), 59);
    let all = rank_top_by_net_exposure(&snap.traders, prices, keep_flat, usize::MAX).expect("rank");
    // 59 − (15 − 1) sp1n − (3 − 1) EibQ2 − 1 each for DEar, 2xmd, 64TW = 40.
    assert_eq!(all.len(), 40);
    let owners: HashSet<Pubkey> = all.iter().map(|m| m.authority).collect();
    assert_eq!(owners.len(), all.len());
    // sp1n keeps its only non-flat account (5,006 bps); EibQ2 keeps FDgug (1,426 bps).
    let kept = |owner: &str| -> Vec<String> {
        all.iter()
            .filter(|m| m.authority == key(owner))
            .map(|m| m.trader.trader.to_string())
            .collect()
    };
    assert_eq!(kept(SP1N), ["DUGirckBgoaW3zoEPhTVVo68pZpXrTKuJrsLBLWcZQo2"]);
    assert_eq!(
        kept("EibQ2VYpzj18qSdEBkmxWVzde7FzamTxVG9rZyY689Yj"),
        ["FDgug8gKV65UxsCb1C3yfob1qSXz93n3fkuJCascymJb"]
    );
}

#[test]
fn order_is_stable_under_input_order() {
    let snap = snapshot_with_authorities();
    let prices = phoenix_mark_prices_1e8(&snap).expect("prices");
    let keep_flat = ExposureFilter {
        min_net_exposure_bps: 0,
        ..ExposureFilter::DEMO
    };
    let ids = |traders: &[TraderSnapshot]| -> Vec<Pubkey> {
        rank_top_by_net_exposure(traders, prices, keep_flat, usize::MAX)
            .expect("rank")
            .iter()
            .map(|m| m.trader.trader)
            .collect()
    };
    let forward = ids(&snap.traders);
    let mut reversed = snap.traders.clone();
    reversed.reverse();
    assert_eq!(ids(&reversed), forward);
    let mut rotated = snap.traders.clone();
    rotated.rotate_left(77);
    assert_eq!(ids(&rotated), forward);
    // Descending exposure; equal exposure ordered by pubkey bytes.
    let all = rank_top_by_net_exposure(&snap.traders, prices, keep_flat, usize::MAX).expect("rank");
    assert!(all.windows(2).all(|w| {
        w[0].net_exposure_bps > w[1].net_exposure_bps
            || (w[0].net_exposure_bps == w[1].net_exposure_bps
                && w[0].trader.trader.to_bytes() < w[1].trader.trader.to_bytes())
    }));
}

#[test]
fn candidate_without_authority_is_an_error() {
    let mut snap = snapshot_with_authorities();
    let prices = phoenix_mark_prices_1e8(&snap).expect("prices");
    let victim = key("CQ7z7M3fDUfxBRtt8oggQEbse9KbQkzssyL7zrLzjJuP");
    if let Some(t) = snap.traders.iter_mut().find(|t| t.trader == victim) {
        t.authority = None;
    }
    let err = rank_top_by_net_exposure(&snap.traders, prices, ExposureFilter::DEMO, 10);
    assert!(
        matches!(err, Err(ReaderError::MissingAuthority { trader }) if trader == victim),
        "{err:?}"
    );
}
