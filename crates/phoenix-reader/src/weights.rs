//! Shadow weights, rankings and Phoenix-derived prices.

use std::cmp::Ordering;

use crate::decode::{overflow, pow10, Snapshot, TraderSnapshot};
use crate::{ReaderError, Weights, ASSETS, TRACKED_SYMBOLS};

/// Internal exposure scale: quote lots × 10^12. Keeps base-lot and lamport
/// conversions exact for up to 12 decimals before the final division.
const EXPOSURE_SCALE_EXP: u32 = 12;

/// Exposure of `amount` native units at `price_1e8`, in quote lots × 10^12.
///
/// quote_lots = amount / 10^decimals × price_1e8 / 1e8 × 1e6
///            = amount × price_1e8 / (10^decimals × 100)
fn exposure_scaled(amount: i128, decimals: i32, price_1e8: u64) -> Result<i128, ReaderError> {
    // amount × price_1e8 × 10^(12 − decimals − 2)
    let exp = i64::from(EXPOSURE_SCALE_EXP) - i64::from(decimals) - 2;
    let base = amount
        .checked_mul(i128::from(price_1e8))
        .ok_or_else(|| overflow("exposure amount × price"))?;
    let shift = u32::try_from(exp.unsigned_abs()).map_err(|_| overflow("exposure exponent"))?;
    let factor = i128::from(pow10(shift)?);
    if exp >= 0 {
        base.checked_mul(factor)
            .ok_or_else(|| overflow("exposure scale"))
    } else {
        // More than 10 decimals: floor toward zero at 1e-12 quote lots.
        Ok(base / factor)
    }
}

fn tracked_index(symbol: &str) -> Option<usize> {
    TRACKED_SYMBOLS.iter().position(|s| *s == symbol)
}

/// Shadow weights for one trader, in basis points (10_000 = 1x), ordered
/// `[SOL, BTC, ETH]`. Matches `index_math::Weights` (`[i32; ASSETS]`).
///
/// - `prices_1e8`: USD prices at scale 1e8, same order, from the configured
///   price source (PLAN.md: `price-feed`, Pyth by default).
/// - `w[a] = exposure[a] / equity × 10_000`, truncated toward zero.
/// - `exposure[a]` = signed perp size × price, plus spot collateral whose
///   exposure symbol is the asset (native SOL counts as long SOL).
/// - Perps in other markets are ignored.
/// - `equity <= 0` gives `[0, 0, 0]`.
/// - Equity is the snapshot equity (Phoenix mark and index prices); it is
///   not re-priced with `prices_1e8`.
/// - A weight beyond `i32` is an error, never clamped.
pub fn weights_bps(
    trader: &TraderSnapshot,
    prices_1e8: [u64; ASSETS],
) -> Result<Weights, ReaderError> {
    for (i, p) in prices_1e8.iter().enumerate() {
        if *p == 0 {
            return Err(ReaderError::ZeroPrice {
                asset: TRACKED_SYMBOLS[i],
            });
        }
    }
    if trader.equity_quote_lots <= 0 {
        return Ok([0; ASSETS]);
    }
    let mut exposure = [0i128; ASSETS];
    for p in &trader.positions {
        if let Some(i) = tracked_index(&p.symbol) {
            let e = exposure_scaled(
                i128::from(p.base_lots),
                i32::from(p.base_lot_decimals),
                prices_1e8[i],
            )?;
            exposure[i] = exposure[i]
                .checked_add(e)
                .ok_or_else(|| overflow("exposure sum"))?;
        }
    }
    for s in &trader.spot {
        if let Some(i) = tracked_index(&s.exposure_symbol) {
            let decimals = i32::try_from(s.decimals).map_err(|_| overflow("spot decimals"))?;
            let e = exposure_scaled(i128::from(s.balance), decimals, prices_1e8[i])?;
            exposure[i] = exposure[i]
                .checked_add(e)
                .ok_or_else(|| overflow("spot exposure sum"))?;
        }
    }
    // bps = exposure_ql / equity × 1e4 = exposure_scaled / (equity × 1e8)
    let denom = i128::from(trader.equity_quote_lots)
        .checked_mul(i128::from(pow10(EXPOSURE_SCALE_EXP - 4)?))
        .ok_or_else(|| overflow("weight denominator"))?;
    let mut w = [0i32; ASSETS];
    for i in 0..ASSETS {
        let bps = exposure[i] / denom;
        w[i] = i32::try_from(bps).map_err(|_| ReaderError::WeightOverflow {
            trader: trader.trader,
            asset: TRACKED_SYMBOLS[i],
            bps,
        })?;
    }
    Ok(w)
}

fn rank_by(
    traders: &[TraderSnapshot],
    n: usize,
    key: impl Fn(&TraderSnapshot) -> Result<i128, ReaderError>,
) -> Result<Vec<&TraderSnapshot>, ReaderError> {
    let mut keyed = traders
        .iter()
        .map(|t| key(t).map(|k| (k, t)))
        .collect::<Result<Vec<_>, _>>()?;
    // Descending by key; ties by trader pubkey bytes ascending (deterministic).
    keyed.sort_by(|(ka, ta), (kb, tb)| match kb.cmp(ka) {
        Ordering::Equal => ta.trader.to_bytes().cmp(&tb.trader.to_bytes()),
        other => other,
    });
    Ok(keyed.into_iter().take(n).map(|(_, t)| t).collect())
}

/// Top `n` by Σ|perp notional| at Phoenix mark over ALL perp markets.
/// No equity filter: a member with equity <= 0 gets zero weights.
pub fn rank_top_by_open_size(
    traders: &[TraderSnapshot],
    n: usize,
) -> Result<Vec<&TraderSnapshot>, ReaderError> {
    rank_by(traders, n, |t| t.open_size_quote_lots().map(i128::from))
}

/// Top `n` by Σ|perp notional| at Phoenix mark over SOL, BTC and ETH only.
/// Use this when members must move the index: other markets weigh zero.
pub fn rank_top_by_tracked_open_size(
    traders: &[TraderSnapshot],
    n: usize,
) -> Result<Vec<&TraderSnapshot>, ReaderError> {
    rank_by(traders, n, |t| {
        t.tracked_open_size_quote_lots().map(i128::from)
    })
}

/// Top `n` by equity (quote lots).
pub fn rank_top_by_equity(
    traders: &[TraderSnapshot],
    n: usize,
) -> Result<Vec<&TraderSnapshot>, ReaderError> {
    rank_by(traders, n, |t| Ok(i128::from(t.equity_quote_lots)))
}

/// SOL, BTC, ETH mark prices at scale 1e8 from the Phoenix PerpAssetMap.
///
/// price_usd = ticks × tick_size × 10^base_lot_decimals / 1e6, so
/// price_1e8 = ticks × tick_size × 10^(base_lot_decimals + 2) (floored when
/// the exponent is negative). This is Phoenix's own mark, not Pyth. It is a
/// test and demo source only; Shadow's price source is `price-feed`.
pub fn phoenix_mark_prices_1e8(snapshot: &Snapshot) -> Result<[u64; ASSETS], ReaderError> {
    let mut out = [0u64; ASSETS];
    for (i, symbol) in TRACKED_SYMBOLS.iter().enumerate() {
        let m = snapshot
            .market_by_symbol(symbol)
            .ok_or(ReaderError::MissingMarket { symbol })?;
        let qlpbl = u128::from(m.mark_quote_lots_per_base_lot()?);
        let exp = i32::from(m.base_lot_decimals) + 2;
        let factor = u128::from(pow10(exp.unsigned_abs())?);
        let p = if exp >= 0 {
            qlpbl
                .checked_mul(factor)
                .ok_or_else(|| overflow("phoenix price scale"))?
        } else {
            qlpbl / factor
        };
        out[i] = u64::try_from(p).map_err(|_| overflow("phoenix price u64"))?;
        if out[i] == 0 {
            return Err(ReaderError::ZeroPrice { asset: symbol });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{Position, SpotHolding};
    use solana_pubkey::Pubkey;

    fn trader(equity: i64, positions: Vec<Position>, spot: Vec<SpotHolding>) -> TraderSnapshot {
        TraderSnapshot {
            trader: Pubkey::new_from_array([1; 32]),
            authority: None,
            gti_node: 1,
            equity_quote_lots: equity,
            collateral_quote_lots: equity,
            positions,
            spot,
            unpriced_spot_assets: vec![],
        }
    }

    fn pos(symbol: &str, base_lots: i64, bld: i8, notional: i64) -> Position {
        Position {
            asset_id: 0,
            symbol: symbol.to_string(),
            base_lots,
            base_lot_decimals: bld,
            notional_quote_lots: notional,
            virtual_quote_lots: 0,
            unrealized_pnl_quote_lots: 0,
            unsettled_funding_quote_lots: 0,
        }
    }

    const PRICES: [u64; 3] = [
        200 * 100_000_000,
        100_000 * 100_000_000,
        4_000 * 100_000_000,
    ];

    #[test]
    fn long_sol_short_btc_ignores_other_markets() {
        // Equity $10_000. Long 10 SOL ($2_000 = 0.2x). Short 0.05 BTC ($5_000 = −0.5x).
        let t = trader(
            10_000_000_000,
            vec![
                pos("SOL", 10_000, 3, 0),  // 1 SOL = 10^3 lots
                pos("BTC", -500, 4, 0),    // 1 BTC = 10^4 lots
                pos("HYPE", 99_999, 2, 0), // ignored
            ],
            vec![],
        );
        assert_eq!(weights_bps(&t, PRICES).unwrap(), [2_000, -5_000, 0]);
    }

    #[test]
    fn native_sol_collateral_is_long_sol() {
        // 5 SOL spot at $200 = $1_000 on $10_000 equity = 0.1x.
        let spot = SpotHolding {
            asset_index: 0xFFFF_0000,
            symbol: "SOL".into(),
            balance: 5_000_000_000,
            decimals: 9,
            exposure_symbol: "SOL".into(),
            notional_quote_lots: 0,
            priced: true,
        };
        let t = trader(10_000_000_000, vec![pos("SOL", -10_000, 3, 0)], vec![spot]);
        // −0.2x perp + 0.1x spot.
        assert_eq!(weights_bps(&t, PRICES).unwrap(), [-1_000, 0, 0]);
    }

    #[test]
    fn negative_base_lot_decimals_and_truncation() {
        // bld = −1: one lot = 10 units. 3 lots ETH = 30 ETH = $120_000 on $70_000 → 17142.857 → 17142.
        let t = trader(70_000_000_000, vec![pos("ETH", 3, -1, 0)], vec![]);
        assert_eq!(weights_bps(&t, PRICES).unwrap(), [0, 0, 17_142]);
        let t = trader(70_000_000_000, vec![pos("ETH", -3, -1, 0)], vec![]);
        assert_eq!(weights_bps(&t, PRICES).unwrap(), [0, 0, -17_142]);
    }

    #[test]
    fn non_positive_equity_and_zero_price() {
        let t = trader(0, vec![pos("SOL", 10_000, 3, 0)], vec![]);
        assert_eq!(weights_bps(&t, PRICES).unwrap(), [0, 0, 0]);
        let t = trader(-5, vec![pos("SOL", 10_000, 3, 0)], vec![]);
        assert_eq!(weights_bps(&t, PRICES).unwrap(), [0, 0, 0]);
        let t = trader(1, vec![], vec![]);
        assert!(matches!(
            weights_bps(&t, [0, 1, 1]),
            Err(ReaderError::ZeroPrice { asset: "SOL" })
        ));
    }

    #[test]
    fn weight_overflow_is_an_error() {
        // $1 equity, $100_000 BTC → 1e9 bps fits; $1e7 BTC → 1e11 bps does not.
        let t = trader(1_000_000, vec![pos("BTC", 1_000_000, 4, 0)], vec![]);
        assert!(matches!(
            weights_bps(&t, PRICES),
            Err(ReaderError::WeightOverflow { asset: "BTC", .. })
        ));
    }

    #[test]
    fn rankings_are_deterministic() {
        let mut a = trader(5, vec![pos("HYPE", 1, 0, 900)], vec![]);
        a.trader = Pubkey::new_from_array([3; 32]);
        let mut b = trader(9, vec![pos("SOL", 1, 0, -500)], vec![]);
        b.trader = Pubkey::new_from_array([2; 32]);
        let mut c = trader(9, vec![pos("BTC", 1, 0, 500)], vec![]);
        c.trader = Pubkey::new_from_array([1; 32]);
        let all = [a.clone(), b.clone(), c.clone()];
        let open: Vec<_> = rank_top_by_open_size(&all, 3)
            .unwrap()
            .iter()
            .map(|t| t.trader)
            .collect();
        assert_eq!(open, [a.trader, c.trader, b.trader]);
        let tracked: Vec<_> = rank_top_by_tracked_open_size(&all, 2)
            .unwrap()
            .iter()
            .map(|t| t.trader)
            .collect();
        assert_eq!(tracked, [c.trader, b.trader]);
        let eq: Vec<_> = rank_top_by_equity(&all, 3)
            .unwrap()
            .iter()
            .map(|t| t.trader)
            .collect();
        assert_eq!(eq, [c.trader, b.trader, a.trader]);
    }
}
