//! "Top 10 Phoenix traders": rank by net directional exposure.
//!
//! - **Net directional exposure** of a trader = Σ over SOL, BTC, ETH of
//!   `|w[a]|`, with `w` from [`weights_bps`] at the given prices. Long and
//!   short in the same asset net out first (that is what `w[a]` holds).
//! - **Filter:** equity at least [`ExposureFilter::min_equity_quote_lots`] and
//!   net exposure at least [`ExposureFilter::min_net_exposure_bps`].
//! - **One account per owner:** traders are keyed by `authority` (wallet). The
//!   owner's account with the larger net exposure stays.
//! - **Order:** net exposure descending, then trader pubkey bytes ascending.

use std::cmp::Ordering;
use std::collections::HashSet;

use solana_pubkey::Pubkey;

use crate::decode::TraderSnapshot;
use crate::rpc::RpcClient;
use crate::weights::weights_bps;
use crate::{fetch_authorities, ReaderError, Weights, ASSETS};

/// Equity floor of the demo index: $1,000 (1 quote lot = 1e-6 USD).
pub const DEMO_MIN_EQUITY_QUOTE_LOTS: i64 = 1_000_000_000;

/// Net exposure floor of the demo index: 100 bps (0.01x of equity).
pub const DEMO_MIN_NET_EXPOSURE_BPS: i64 = 100;

/// Who may join the net-exposure ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExposureFilter {
    /// Minimum equity, quote lots (inclusive).
    pub min_equity_quote_lots: i64,
    /// Minimum Σ|w| in bps (inclusive). `0` keeps flat accounts.
    pub min_net_exposure_bps: i64,
}

impl ExposureFilter {
    /// The "Top 10 Phoenix traders" demo filter: $1,000 equity, 100 bps.
    pub const DEMO: Self = Self {
        min_equity_quote_lots: DEMO_MIN_EQUITY_QUOTE_LOTS,
        min_net_exposure_bps: DEMO_MIN_NET_EXPOSURE_BPS,
    };
}

/// One trader that passed the filter, with its weights at the given prices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExposureCandidate<'a> {
    pub trader: &'a TraderSnapshot,
    pub weights: Weights,
    /// Σ|weights| in bps.
    pub net_exposure_bps: i64,
}

/// One member of the ranking. `authority` is the owner wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExposureMember<'a> {
    pub trader: &'a TraderSnapshot,
    pub authority: Pubkey,
    pub weights: Weights,
    /// Σ|weights| in bps.
    pub net_exposure_bps: i64,
}

/// Σ|w| in bps. Three `i32` magnitudes always fit `i64`.
pub fn net_exposure_bps(w: &Weights) -> i64 {
    w.iter().map(|x| i64::from(*x).abs()).sum()
}

/// Traders that pass `filter` at `prices_1e8`, in ranking order. Owners are
/// not needed here; use this to choose whose authority to fetch.
pub fn net_exposure_candidates<'a>(
    traders: &'a [TraderSnapshot],
    prices_1e8: [u64; ASSETS],
    filter: ExposureFilter,
) -> Result<Vec<ExposureCandidate<'a>>, ReaderError> {
    let mut out = Vec::new();
    for trader in traders {
        if trader.equity_quote_lots < filter.min_equity_quote_lots {
            continue;
        }
        let weights = weights_bps(trader, prices_1e8)?;
        let net = net_exposure_bps(&weights);
        if net < filter.min_net_exposure_bps {
            continue;
        }
        out.push(ExposureCandidate {
            trader,
            weights,
            net_exposure_bps: net,
        });
    }
    // Descending exposure; ties by trader pubkey bytes ascending.
    out.sort_by(|a, b| match b.net_exposure_bps.cmp(&a.net_exposure_bps) {
        Ordering::Equal => a.trader.trader.to_bytes().cmp(&b.trader.trader.to_bytes()),
        other => other,
    });
    Ok(out)
}

/// Top `n` traders by net directional exposure, one account per owner.
///
/// Every candidate (see [`net_exposure_candidates`]) must have `authority`
/// set; a missing one is [`ReaderError::MissingAuthority`], never skipped.
pub fn rank_top_by_net_exposure<'a>(
    traders: &'a [TraderSnapshot],
    prices_1e8: [u64; ASSETS],
    filter: ExposureFilter,
    n: usize,
) -> Result<Vec<ExposureMember<'a>>, ReaderError> {
    let candidates = net_exposure_candidates(traders, prices_1e8, filter)?;
    let mut owners = HashSet::new();
    let mut out = Vec::new();
    for c in candidates {
        let authority = c.trader.authority.ok_or(ReaderError::MissingAuthority {
            trader: c.trader.trader,
        })?;
        // Candidates are sorted, so the first account of an owner is its largest.
        if !owners.insert(authority) || out.len() >= n {
            continue;
        }
        out.push(ExposureMember {
            trader: c.trader,
            authority,
            weights: c.weights,
            net_exposure_bps: c.net_exposure_bps,
        });
    }
    Ok(out)
}

/// Fill `authority` for every candidate that lacks it, from its trader
/// account (PDA-checked by [`crate::authority_from_trader_account`]).
/// Returns the raw trader account bytes, for fixtures.
pub fn fetch_candidate_authorities(
    rpc: &RpcClient,
    traders: &mut [TraderSnapshot],
    prices_1e8: [u64; ASSETS],
    filter: ExposureFilter,
) -> Result<Vec<(Pubkey, Vec<u8>)>, ReaderError> {
    let missing: HashSet<Pubkey> = net_exposure_candidates(traders, prices_1e8, filter)?
        .iter()
        .filter(|c| c.trader.authority.is_none())
        .map(|c| c.trader.trader)
        .collect();
    let mut need: Vec<TraderSnapshot> = traders
        .iter()
        .filter(|t| missing.contains(&t.trader))
        .cloned()
        .collect();
    let raw = fetch_authorities(rpc, &mut need)?;
    for filled in need {
        if let Some(t) = traders.iter_mut().find(|t| t.trader == filled.trader) {
            t.authority = filled.authority;
        }
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::Position;

    const PRICES: [u64; ASSETS] = [
        200 * 100_000_000,
        100_000 * 100_000_000,
        4_000 * 100_000_000,
    ];

    /// Trader `id` owned by `owner`, equity `equity_usd`, long `sol` SOL (1 SOL = 10^3 lots).
    fn t(id: u8, owner: u8, equity_usd: i64, sol_lots: i64) -> TraderSnapshot {
        TraderSnapshot {
            trader: Pubkey::new_from_array([id; 32]),
            authority: Some(Pubkey::new_from_array([owner; 32])),
            gti_node: 1,
            equity_quote_lots: equity_usd * 1_000_000,
            collateral_quote_lots: equity_usd * 1_000_000,
            positions: vec![Position {
                asset_id: 0,
                symbol: "SOL".into(),
                base_lots: sol_lots,
                base_lot_decimals: 3,
                notional_quote_lots: 0,
                virtual_quote_lots: 0,
                unrealized_pnl_quote_lots: 0,
                unsettled_funding_quote_lots: 0,
            }],
            spot: vec![],
            unpriced_spot_assets: vec![],
        }
    }

    fn ids(m: &[ExposureMember<'_>]) -> Vec<u8> {
        m.iter().map(|m| m.trader.trader.to_bytes()[0]).collect()
    }

    #[test]
    fn net_exposure_is_sum_of_abs() {
        assert_eq!(net_exposure_bps(&[-3, 4, -5]), 12);
        assert_eq!(
            net_exposure_bps(&[i32::MIN, i32::MIN, i32::MIN]),
            3 * 2_147_483_648
        );
    }

    #[test]
    fn same_owner_keeps_larger_exposure() {
        // $10,000 equity each. 1 SOL = $200 = 200 bps.
        let all = [
            t(1, 9, 10_000, 10_000),  // owner 9: 10 SOL = 2_000 bps
            t(2, 9, 10_000, 50_000),  // owner 9: 50 SOL = 10_000 bps (kept)
            t(3, 7, 10_000, -20_000), // owner 7: short 20 SOL = 4_000 bps
        ];
        let top = rank_top_by_net_exposure(&all, PRICES, ExposureFilter::DEMO, 10).unwrap();
        assert_eq!(ids(&top), [2, 3]);
        assert_eq!(top[1].weights, [-4_000, 0, 0]);
        // n = 2 must not be filled by the removed duplicate.
        let top2 = rank_top_by_net_exposure(&all, PRICES, ExposureFilter::DEMO, 2).unwrap();
        assert_eq!(ids(&top2), [2, 3]);
    }

    #[test]
    fn filters_are_inclusive_and_ties_use_pubkey() {
        // 1 SOL = $200.
        let all = [
            t(5, 5, 999, 50_000),     // $999 equity: out (50 SOL on $999 = 100_100 bps)
            t(4, 4, 1_000, 5_000),    // $1,000 equity, 5 SOL = 10_000 bps: in
            t(3, 3, 1_000, 5_000),    // same exposure: ranks before 4 (pubkey)
            t(2, 2, 100_000, 499),    // 0.499 SOL = $99.80 on $100,000 = 9 bps: out
            t(1, 1, 100_000, 50_000), // 50 SOL = $10,000 on $100,000 = 1_000 bps: in
        ];
        let top = rank_top_by_net_exposure(&all, PRICES, ExposureFilter::DEMO, 10).unwrap();
        assert_eq!(ids(&top), [3, 4, 1]);
        let boundary = ExposureFilter {
            min_equity_quote_lots: 999_000_000,
            min_net_exposure_bps: 9,
        };
        let top = rank_top_by_net_exposure(&all, PRICES, boundary, 10).unwrap();
        assert_eq!(ids(&top), [5, 3, 4, 1, 2]);
    }

    #[test]
    fn missing_authority_on_a_candidate_is_an_error() {
        let mut a = t(1, 1, 10_000, 10_000);
        a.authority = None;
        let all = [a, t(2, 2, 10_000, 1)];
        assert!(matches!(
            rank_top_by_net_exposure(&all, PRICES, ExposureFilter::DEMO, 10),
            Err(ReaderError::MissingAuthority { .. })
        ));
        // A trader that fails the filter needs no authority.
        let mut small = t(3, 3, 10, 10_000);
        small.authority = None;
        let ok = [t(1, 1, 10_000, 10_000), small];
        assert_eq!(
            ids(&rank_top_by_net_exposure(&ok, PRICES, ExposureFilter::DEMO, 10).unwrap()),
            [1]
        );
    }
}
