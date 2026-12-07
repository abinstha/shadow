//! Offline tests on real Phoenix mainnet account bytes saved at slot 477678441
//! (`fixtures/mainnet`, written by `examples/top_traders.rs --save-fixture`).

use std::path::{Path, PathBuf};

use phoenix_reader::{
    authority_from_trader_account, decode_snapshot, load_fixture, phoenix_mark_prices_1e8,
    rank_top_by_equity, rank_top_by_open_size, rank_top_by_tracked_open_size, save_fixture,
    weights_bps, RawSnapshot, ReaderError, Snapshot, PHOENIX_PROGRAM_ID,
};
use phoenix_rise::math::{calculate_unrealized_pnl, SignedBaseLots, SignedQuoteLots};
use solana_pubkey::Pubkey;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/mainnet")
}

fn raw() -> RawSnapshot {
    load_fixture(&fixture_dir()).expect("fixture loads")
}

fn snapshot() -> Snapshot {
    decode_snapshot(&raw()).expect("fixture decodes")
}

fn key(s: &str) -> Pubkey {
    s.parse().expect("valid pubkey")
}

#[test]
fn decodes_real_mainnet_accounts() {
    let raw = raw();
    assert_eq!(raw.context_slot, 477_678_441);
    assert_eq!(raw.program_id, PHOENIX_PROGRAM_ID);
    let sizes: Vec<usize> = raw.account_sizes().iter().map(|(_, _, n)| *n).collect();
    // GlobalConfig, PerpAssetMap, GTI[0], ATB[0].
    assert_eq!(sizes, [2_560, 1_622_064, 28_704, 78_856]);

    let snap = decode_snapshot(&raw).expect("decode");
    assert_eq!(snap.traders.len(), 161);
    assert_eq!(snap.gti_capacity, 447);
    assert_eq!(snap.atb_entries, 767);
    assert_eq!(snap.markets.len(), 115);
    assert_eq!(snap.spot_assets.len(), 6);
    for (symbol, id, bld, mark) in [
        ("SOL", 0, 2, 5_743),
        ("BTC", 1, 4, 44_710),
        ("ETH", 2, 3, 14_037),
    ] {
        let m = snap.market_by_symbol(symbol).expect("tracked market");
        assert_eq!(
            (m.asset_id, m.base_lot_decimals, m.tick_size, m.mark_ticks),
            (id, bld, 100, mark)
        );
    }
    // $57.43, $44,710, $1,403.70 at scale 1e8.
    assert_eq!(
        phoenix_mark_prices_1e8(&snap).expect("prices"),
        [5_743_000_000, 4_471_000_000_000, 140_370_000_000]
    );
}

#[test]
fn equity_is_the_sum_of_its_parts_and_upnl_matches_sdk() {
    let snap = snapshot();
    for t in &snap.traders {
        let mut sum = i128::from(t.collateral_quote_lots);
        for p in &t.positions {
            let m = snap
                .markets
                .iter()
                .find(|m| m.asset_id == p.asset_id)
                .expect("market");
            let sdk = calculate_unrealized_pnl(
                SignedBaseLots::new(p.base_lots),
                SignedQuoteLots::new(p.virtual_quote_lots),
                m.mark_ticks * m.tick_size,
            );
            assert_eq!(
                sdk.as_inner(),
                p.unrealized_pnl_quote_lots,
                "trader {}",
                t.trader
            );
            sum += i128::from(p.unrealized_pnl_quote_lots)
                + i128::from(p.unsettled_funding_quote_lots);
        }
        for s in &t.spot {
            sum += i128::from(s.notional_quote_lots);
        }
        assert_eq!(sum, i128::from(t.equity_quote_lots), "trader {}", t.trader);
        assert!(t.unpriced_spot_assets.is_empty());
    }
}

#[test]
fn golden_trader_with_spot_sol_counts_spot_as_long_sol() {
    let snap = snapshot();
    let t = snap
        .traders
        .iter()
        .find(|t| t.trader == key("9jutoq2dDdEfCigxmXty9HMBaNHPHSpqCsLTgQ8i5rjb"))
        .expect("trader present");
    assert_eq!(t.collateral_quote_lots, 19_044_086_783);
    assert_eq!(t.equity_quote_lots, 20_347_486_783);
    let sol = t
        .positions
        .iter()
        .find(|p| p.symbol == "SOL")
        .expect("SOL perp");
    // 2,000 SOL long at $57.43.
    assert_eq!(
        (sol.base_lots, sol.notional_quote_lots),
        (200_000, 114_860_000_000)
    );
    assert_eq!(
        (
            sol.unrealized_pnl_quote_lots,
            sol.unsettled_funding_quote_lots
        ),
        (-6_728_000_000, -8_800_000)
    );
    let spot = &t.spot[0];
    // 140 SOL spot at $57.43.
    assert_eq!(
        (spot.symbol.as_str(), spot.balance, spot.notional_quote_lots),
        ("SOL", 140_000_000_000, 8_040_200_000)
    );

    // Fixed prices: SOL $60. Exposure (2,000 + 140) × $60 = $128,400.
    // $128,400 / $20,347.486783 = 6.31036… → 63,103 bps.
    let fixed = [6_000_000_000, 4_500_000_000_000, 140_000_000_000];
    assert_eq!(weights_bps(t, fixed).expect("weights"), [63_103, 0, 0]);
    let mark = phoenix_mark_prices_1e8(&snap).expect("prices");
    assert_eq!(weights_bps(t, mark).expect("weights"), [60_400, 0, 0]);
}

#[test]
fn golden_multi_asset_trader() {
    let snap = snapshot();
    let t = snap
        .traders
        .iter()
        .find(|t| t.trader == key("DUGirckBgoaW3zoEPhTVVo68pZpXrTKuJrsLBLWcZQo2"))
        .expect("trader present");
    assert_eq!(t.equity_quote_lots, 6_416_586_293_979);
    // SOL −7,600.92, BTC −59.6781, ETH +76.805 at $60 / $45,000 / $1,400:
    // −$456,055.20, −$2,685,514.50, +$107,527.00 on $6,416,586.29.
    let fixed = [6_000_000_000, 4_500_000_000_000, 140_000_000_000];
    assert_eq!(weights_bps(t, fixed).expect("weights"), [-710, -4_185, 167]);
}

#[test]
fn rankings_on_real_data() {
    let snap = snapshot();
    let top: Vec<String> = rank_top_by_open_size(&snap.traders, 10)
        .expect("rank")
        .iter()
        .map(|t| t.trader.to_string())
        .collect();
    assert_eq!(
        top,
        [
            "BrBazJVX7H6EjKDW18CSAPj1nmZsvNwX31UKketzaZP7",
            "DUGirckBgoaW3zoEPhTVVo68pZpXrTKuJrsLBLWcZQo2",
            "HMvgP5p9oPz8PiKGXiEdYzZDnK7SwqDmfBRib6UUuQUk",
            "9jutoq2dDdEfCigxmXty9HMBaNHPHSpqCsLTgQ8i5rjb",
            "9Cxsw2eYt1qJ3NWQRSM38nf1qQ3refySGXQpEaC4LcDQ",
            "FfJbirSohDVenmsjymd4uPL2KsmRGqQ4TN74PeztDtTJ",
            "FDgug8gKV65UxsCb1C3yfob1qSXz93n3fkuJCascymJb",
            "RdwgJiyHo3V1eKWaX9GhUKQGG9v4xSjdRSgGTEfCcxq",
            "DtECDBRyh22dU4be2pVXjjxgv1YNB34UMM1nsva8pSiY",
            "J8LwwCPm1tbL3qF91zNXuVpALgrqhfJmu8ev63eZSL2Q",
        ]
    );
    let by_equity = rank_top_by_equity(&snap.traders, 161).expect("rank");
    assert_eq!(by_equity.len(), 161);
    assert!(by_equity
        .windows(2)
        .all(|w| w[0].equity_quote_lots >= w[1].equity_quote_lots));
    assert_eq!(
        by_equity[0].trader,
        key("DUGirckBgoaW3zoEPhTVVo68pZpXrTKuJrsLBLWcZQo2")
    );
    let tracked = rank_top_by_tracked_open_size(&snap.traders, 3).expect("rank");
    assert_eq!(
        tracked[0].trader,
        key("DUGirckBgoaW3zoEPhTVVo68pZpXrTKuJrsLBLWcZQo2")
    );
}

#[test]
fn authorities_decode_from_saved_trader_accounts() {
    let dir = fixture_dir().join("traders");
    let csv = std::fs::read_to_string(dir.join("authorities.csv")).expect("csv");
    let mut n = 0;
    for line in csv.lines() {
        let (trader, authority) = line.split_once(',').expect("two columns");
        let trader = key(trader);
        let data = std::fs::read(dir.join(format!("{trader}.bin"))).expect("trader bytes");
        let got =
            authority_from_trader_account(&trader, &data, &PHOENIX_PROGRAM_ID).expect("decode");
        assert_eq!(got, key(authority));
        // One flipped authority byte breaks the PDA check.
        let mut bad = data.clone();
        bad[56] ^= 1; // discriminant 8 + SequenceNumber 16 + key 32 → authority at 56
        assert!(matches!(
            authority_from_trader_account(&trader, &bad, &PHOENIX_PROGRAM_ID),
            Err(ReaderError::Identity { .. })
        ));
        n += 1;
    }
    // 10 from the open-size top 10, plus every other trader with >= $1,000.
    assert_eq!(n, 59);
}

#[test]
fn corrupt_or_mismatched_accounts_are_errors() {
    let good = raw();

    let mut r = good.clone();
    let len = r.atb[0].1.len();
    r.atb[0].1.truncate(len - 1);
    assert!(matches!(
        decode_snapshot(&r),
        Err(ReaderError::Decode { .. })
    ));

    let mut r = good.clone();
    std::mem::swap(&mut r.gti, &mut r.atb);
    assert!(matches!(
        decode_snapshot(&r),
        Err(ReaderError::Decode { .. })
    ));

    let mut r = good.clone();
    r.perp_asset_map_address = Pubkey::new_from_array([7; 32]);
    assert!(matches!(
        decode_snapshot(&r),
        Err(ReaderError::Identity { .. })
    ));

    let mut r = good;
    r.perp_asset_map[0] ^= 0xFF;
    assert!(matches!(
        decode_snapshot(&r),
        Err(ReaderError::Decode { .. })
    ));
}

#[test]
fn fixture_round_trip() {
    let original = raw();
    let dir = std::env::temp_dir().join(format!("phoenix-reader-rt-{}", std::process::id()));
    save_fixture(&original, &dir).expect("save");
    let loaded = load_fixture(&dir).expect("load");
    std::fs::remove_dir_all(&dir).expect("cleanup");
    assert_eq!(loaded, original);
}

/// Live check against mainnet. Run with `cargo test -p phoenix-reader -- --ignored`.
#[test]
#[ignore = "needs network"]
fn live_mainnet_snapshot() {
    let url = phoenix_reader::rpc_url_from_env();
    let (raw, snap) = phoenix_reader::fetch_full(&url).expect("live fetch");
    assert!(raw.context_slot > 477_678_441);
    assert!(!snap.traders.is_empty());
    for symbol in ["SOL", "BTC", "ETH"] {
        assert!(snap.market_by_symbol(symbol).is_some(), "{symbol}");
    }
}
