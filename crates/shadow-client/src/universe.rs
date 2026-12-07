//! Builds the combo universe off-chain: the top `n` Phoenix traders by net
//! exposure (`phoenix_reader::rank_top_by_net_exposure`, `ExposureFilter::DEMO`,
//! one account per owner) at live prices from the configured `price-feed` source.
//! This is the disclosed trust point: the program stores what the admin sends.

use phoenix_reader::{ExposureFilter, TraderSnapshot};
use price_feed::{PriceSource, Quote};

use crate::{ClientError, Pubkey, Result};

/// One ranked universe member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniverseMember {
    /// Phoenix trader account (what the Feed stores).
    pub trader: Pubkey,
    /// Owner wallet.
    pub authority: Pubkey,
    /// Equity in quote lots (1e-6 USD).
    pub equity_quote_lots: i64,
    /// `[SOL, BTC, ETH]` in bps at the ranking prices.
    pub weights: [i32; 3],
    pub net_exposure_bps: i64,
}

/// Prices used for the ranking, with their source and publish times.
#[derive(Debug, Clone)]
pub struct RankingPrices {
    pub source: &'static str,
    pub quotes: [Quote; 3],
}

fn pk(p: &phoenix_reader::net_exposure::ExposureMember<'_>) -> (Pubkey, Pubkey) {
    (
        Pubkey::new_from_array(p.trader.trader.to_bytes()),
        Pubkey::new_from_array(p.authority.to_bytes()),
    )
}

/// Latest prices from the source chosen by `PRICE_SOURCE` (default `coingecko`).
/// No fallback: a failing source is an error.
pub fn live_prices() -> Result<RankingPrices> {
    let source = price_feed::from_env().map_err(|e| ClientError::Price(e.to_string()))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| ClientError::Price(format!("tokio runtime: {e}")))?;
    let quotes = rt
        .block_on(source.latest())
        .map_err(|e| ClientError::Price(e.to_string()))?;
    Ok(RankingPrices { source: source.name(), quotes })
}

/// Top `n` by net exposure from `traders` at `prices_1e8`. Fewer than `n` ranked
/// traders is an error, never a smaller universe.
pub fn rank(traders: &[TraderSnapshot], prices_1e8: [u64; 3], n: usize) -> Result<Vec<UniverseMember>> {
    let ranked = phoenix_reader::rank_top_by_net_exposure(traders, prices_1e8, ExposureFilter::DEMO, n)
        .map_err(|e| ClientError::Phoenix(e.to_string()))?;
    if ranked.len() != n {
        return Err(ClientError::Phoenix(format!(
            "ranked {} traders, need {n} (ExposureFilter::DEMO: equity >= {} quote lots, net exposure >= {} bps, one per owner)",
            ranked.len(),
            ExposureFilter::DEMO.min_equity_quote_lots,
            ExposureFilter::DEMO.min_net_exposure_bps
        )));
    }
    Ok(ranked
        .iter()
        .map(|m| {
            let (trader, authority) = pk(m);
            UniverseMember {
                trader,
                authority,
                equity_quote_lots: m.trader.equity_quote_lots,
                weights: m.weights,
                net_exposure_bps: m.net_exposure_bps,
            }
        })
        .collect())
}

/// Fetches every active Phoenix trader from mainnet (`phoenix_rpc`), fills the
/// owners of the ranking candidates, and ranks the top `n` at `prices_1e8`.
pub fn fetch_and_rank(phoenix_rpc: &str, prices_1e8: [u64; 3], n: usize) -> Result<Vec<UniverseMember>> {
    let mut traders =
        phoenix_reader::fetch_snapshot(phoenix_rpc).map_err(|e| ClientError::Phoenix(e.to_string()))?;
    let rpc = phoenix_reader::RpcClient::new(phoenix_rpc).map_err(|e| ClientError::Phoenix(e.to_string()))?;
    phoenix_reader::fetch_candidate_authorities(&rpc, &mut traders, prices_1e8, ExposureFilter::DEMO)
        .map_err(|e| ClientError::Phoenix(e.to_string()))?;
    rank(&traders, prices_1e8, n)
}
