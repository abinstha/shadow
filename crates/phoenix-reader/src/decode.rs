//! Decode a [`RawSnapshot`] into markets and per-trader equity and positions.
//!
//! # Equity
//!
//! `equity_quote_lots` mirrors the SDK's
//! `phoenix_rise_math::TraderPortfolioMargin::portfolio_value()`
//! (`phoenix-rise-math` 0.14.0, `portfolio.rs`):
//!
//! ```text
//! equity = quote_lot_collateral            (GTI TraderState)
//!        + Σ unrealized_pnl                 (per perp position, at Phoenix mark)
//!        + Σ unsettled_funding              (per perp position)
//!        + Σ spot_collateral_notional       (native SOL and SPL, undiscounted)
//! ```
//!
//! - `unrealized_pnl = base_lots × (mark_ticks × tick_size) + virtual_quote_lots`.
//!   Same formula as SDK `calculate_unrealized_pnl` (`trader_position.rs`),
//!   rewritten with checked arithmetic because the SDK version saturates.
//!   The mark is `PerpAssetMetadata::oracle_price().mark_price.price` (ticks
//!   and slot) from the on-chain PerpAssetMap. `finalized_mark_price()` is 0
//!   for live markets (seen on mainnet, slot 477673795), so it is not used.
//!   A held market with a zero mark is an error.
//! - `unsettled_funding = −(cumulative_funding_rate − position.cumulative_funding_snapshot)
//!   × base_lots`. Same formula as SDK `margin.rs` (`compute_margin` for a
//!   position). The rate is the PerpAssetMap `FundingAccumulator`.
//! - Spot notional uses the SDK `notional_spot_collateral`
//!   (`spot_collateral.rs`). A spot asset bound to a perp is valued at that
//!   perp's **mark** price; one with no bound perp at its own oracle price.
//!   **Deviation from the SDK:** the SDK values bound spot at the perp's
//!   *index* price, which is not stored on-chain (`last_known_index_price`
//!   is 0 for SOL/BTC/ETH on mainnet; the SDK reads it from the HTTP API).
//!   Mark and oracle spot prices differed by about 1 tick (0.02%) for SOL at
//!   slot 477673795. An oracle-priced asset with no price is worth zero, as
//!   in the SDK and on-chain; it is listed in `unpriced_spot_assets`.
//!
//! Units: one quote lot is 1e-6 USD (SDK `market_math.rs`,
//! `QUOTE_LOT_DECIMALS = 6`), the same scale as USDC base units.
//!
//! Only **active (hot)** traders are covered: those in the Global Trader
//! Index. Their authoritative state lives in GTI and ATB, as in the SDK's
//! `build_trader_snapshot` (`phoenix-rise-core` 0.14.0).

use std::collections::HashMap;

use phoenix_rise::accounts::active_trader_buffer::ActiveTraderBuffer;
use phoenix_rise::accounts::global_config::GlobalConfig;
use phoenix_rise::accounts::global_trader_index::GlobalTraderIndex;
use phoenix_rise::accounts::perp_asset_map::PerpAssetMap;
use phoenix_rise::accounts::trader::{LOCKED_DEPOSIT_ASSET_INDEX, NATIVE_SOL_ASSET_INDEX};
use phoenix_rise::math::{notional_spot_collateral, QuoteLotsPerBaseLot};
use solana_pubkey::Pubkey;

use crate::raw::RawSnapshot;
use crate::{ReaderError, TRACKED_SYMBOLS};

/// One perp market from the on-chain PerpAssetMap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Market {
    pub asset_id: u32,
    pub symbol: String,
    /// One human base unit = 10^base_lot_decimals base lots.
    pub base_lot_decimals: i8,
    /// Quote lots per base lot per tick.
    pub tick_size: u64,
    /// Mark price in ticks (`oracle_price().mark_price.price.ticks`).
    pub mark_ticks: u64,
    /// Slot the mark price was written.
    pub mark_slot: u64,
    /// Quote lots per base lot.
    pub cumulative_funding_rate: i64,
}

impl Market {
    /// Mark price in quote lots per base lot. Zero mark is an error.
    pub fn mark_quote_lots_per_base_lot(&self) -> Result<u64, ReaderError> {
        if self.mark_ticks == 0 {
            return Err(ReaderError::ZeroMark {
                symbol: self.symbol.clone(),
            });
        }
        self.mark_ticks
            .checked_mul(self.tick_size)
            .ok_or_else(|| overflow(format!("{} mark × tick_size", self.symbol)))
    }
}

/// How a spot collateral asset is priced (from GlobalConfig / PerpAssetMap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotPricing {
    /// Mark price of this perp asset id (see module docs).
    Perp(u32),
    /// Own oracle price, per base lot.
    Oracle {
        ticks: u64,
        tick_size: u64,
        base_lot_decimals: i8,
    },
    /// Oracle price never written: valued at zero (SDK and on-chain rule).
    Unpriced,
}

/// A spot collateral asset (native SOL or SPL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotAsset {
    pub asset_index: u32,
    pub symbol: String,
    /// Native-unit decimals (9 for SOL).
    pub decimals: u32,
    pub pricing: SpotPricing,
}

/// One perp position of a trader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub asset_id: u32,
    pub symbol: String,
    /// Signed size in base lots (long > 0).
    pub base_lots: i64,
    /// One human base unit = 10^base_lot_decimals base lots.
    pub base_lot_decimals: i8,
    /// Signed notional at Phoenix mark, quote lots (1e-6 USD).
    pub notional_quote_lots: i64,
    /// Virtual quote lot position (entry cost, sign opposite to size).
    pub virtual_quote_lots: i64,
    pub unrealized_pnl_quote_lots: i64,
    pub unsettled_funding_quote_lots: i64,
}

/// One spot collateral holding of a trader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotHolding {
    pub asset_index: u32,
    pub symbol: String,
    /// Balance in native units (lamports for SOL).
    pub balance: u64,
    pub decimals: u32,
    /// Symbol whose price exposure this holding carries: the bound perp's
    /// symbol, else the spot symbol ("SOL" for native SOL).
    pub exposure_symbol: String,
    /// Undiscounted notional, quote lots (1e-6 USD). Zero when unpriced.
    pub notional_quote_lots: u64,
    pub priced: bool,
}

/// One active trader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraderSnapshot {
    /// Trader account (PDA), not the wallet.
    pub trader: Pubkey,
    /// Wallet that owns the trader account. GTI/ATB do not store it; `None`
    /// until [`crate::fetch_authorities`] fills it from the trader account.
    pub authority: Option<Pubkey>,
    /// Snapshot-local GTI node pointer.
    pub gti_node: u32,
    /// Equity in quote lots (1e-6 USD). See the module docs.
    pub equity_quote_lots: i64,
    pub collateral_quote_lots: i64,
    pub positions: Vec<Position>,
    pub spot: Vec<SpotHolding>,
    /// Spot asset indexes held with no price (valued at zero).
    pub unpriced_spot_assets: Vec<u32>,
}

impl TraderSnapshot {
    /// Σ |perp notional| at Phoenix mark over all markets, quote lots.
    pub fn open_size_quote_lots(&self) -> Result<u64, ReaderError> {
        self.positions.iter().try_fold(0u64, |acc, p| {
            acc.checked_add(p.notional_quote_lots.unsigned_abs())
                .ok_or_else(|| overflow("open size sum"))
        })
    }

    /// Σ |perp notional| at Phoenix mark over SOL, BTC and ETH only.
    pub fn tracked_open_size_quote_lots(&self) -> Result<u64, ReaderError> {
        self.positions
            .iter()
            .filter(|p| TRACKED_SYMBOLS.contains(&p.symbol.as_str()))
            .try_fold(0u64, |acc, p| {
                acc.checked_add(p.notional_quote_lots.unsigned_abs())
                    .ok_or_else(|| overflow("tracked open size sum"))
            })
    }
}

/// A decoded snapshot.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub context_slot: u64,
    pub markets: Vec<Market>,
    pub spot_assets: Vec<SpotAsset>,
    pub traders: Vec<TraderSnapshot>,
    /// GTI capacity (nodes) and ATB entry count, for reporting.
    pub gti_capacity: usize,
    pub atb_entries: usize,
}

impl Snapshot {
    pub fn market_by_symbol(&self, symbol: &str) -> Option<&Market> {
        self.markets.iter().find(|m| m.symbol == symbol)
    }
}

pub(crate) fn overflow(context: impl Into<String>) -> ReaderError {
    ReaderError::Overflow {
        context: context.into(),
    }
}

fn decode_err(
    account: &str,
) -> impl Fn(phoenix_rise::accounts::PhoenixAccountDecodeError) -> ReaderError + '_ {
    move |source| ReaderError::Decode {
        account: account.to_string(),
        source,
    }
}

fn i64_of(value: i128, context: &str) -> Result<i64, ReaderError> {
    i64::try_from(value).map_err(|_| overflow(context.to_string()))
}

/// 10^exp as u64, checked.
pub(crate) fn pow10(exp: u32) -> Result<u64, ReaderError> {
    10u64
        .checked_pow(exp)
        .ok_or_else(|| overflow(format!("10^{exp}")))
}

/// Same asset-index bands the SDK accepts (`trader_snapshot.rs`,
/// `supported_entry`).
fn supported_entry(asset: u32) -> bool {
    asset < 0xFF00_0000
        || asset & 0xFFFF_0000 == 0xFFFE_0000
        || asset == NATIVE_SOL_ASSET_INDEX
        || asset == LOCKED_DEPOSIT_ASSET_INDEX
}

fn decode_markets(pam: &PerpAssetMap<'_>) -> Result<Vec<Market>, ReaderError> {
    let mut markets: Vec<Market> = Vec::new();
    for entry in pam.iter() {
        let entry = entry.map_err(decode_err("PerpAssetMap"))?;
        let m = &entry.metadata;
        let params = m.static_market_params();
        let market = Market {
            asset_id: params.asset_id(),
            symbol: entry.symbol.as_str().to_string(),
            base_lot_decimals: params.base_lot_decimals,
            tick_size: params.tick_size.as_inner(),
            mark_ticks: m.oracle_price().mark_price.price.ticks.as_inner(),
            mark_slot: m.oracle_price().mark_price.price.slot,
            cumulative_funding_rate: m.funding_accumulator().cumulative_funding_rate.as_inner(),
        };
        if markets.iter().any(|x| x.asset_id == market.asset_id) {
            return Err(ReaderError::Identity {
                reason: format!(
                    "duplicate perp asset id {} in PerpAssetMap",
                    market.asset_id
                ),
            });
        }
        markets.push(market);
    }
    Ok(markets)
}

fn decode_spot_assets(
    config: &GlobalConfig,
    pam: &PerpAssetMap<'_>,
) -> Result<Vec<SpotAsset>, ReaderError> {
    let mut out = Vec::new();
    let pricing_of =
        |meta: &phoenix_rise::accounts::spot_collateral::SpotCollateralMetadata| match meta
            .get_asset_id()
        {
            Some(id) => SpotPricing::Perp(id),
            None => match meta.oracle_price().and_then(|o| o.price()) {
                Some(p) => SpotPricing::Oracle {
                    ticks: p.ticks.as_inner(),
                    tick_size: p.tick_size.as_inner(),
                    base_lot_decimals: p.base_lot_decimals,
                },
                None => SpotPricing::Unpriced,
            },
        };
    let native = config.native_sol_spot_metadata();
    if !native.is_zeroed() {
        out.push(SpotAsset {
            asset_index: NATIVE_SOL_ASSET_INDEX,
            symbol: "SOL".to_string(),
            decimals: native.decimals(),
            pricing: pricing_of(native),
        });
    }
    for asset in pam.spot_collaterals() {
        let asset = asset.map_err(decode_err("PerpAssetMap spot collateral"))?;
        out.push(SpotAsset {
            asset_index: asset.asset_index,
            symbol: asset.symbol.as_str().to_string(),
            decimals: asset.metadata.decimals(),
            pricing: pricing_of(&asset.metadata),
        });
    }
    Ok(out)
}

/// Value a spot balance with the SDK's `notional_spot_collateral`.
/// Returns `None` when the asset has no price (SDK: worth zero).
fn spot_notional(
    asset: &SpotAsset,
    balance: u64,
    markets: &HashMap<u32, &Market>,
) -> Result<Option<u64>, ReaderError> {
    let (ticks, tick_size, base_lot_decimals) = match &asset.pricing {
        SpotPricing::Perp(id) => {
            let market = markets.get(id).ok_or_else(|| ReaderError::Identity {
                reason: format!(
                    "spot asset {} is bound to unknown perp asset {id}",
                    asset.symbol
                ),
            })?;
            if market.mark_ticks == 0 {
                return Err(ReaderError::ZeroMark {
                    symbol: market.symbol.clone(),
                });
            }
            (
                market.mark_ticks,
                market.tick_size,
                market.base_lot_decimals,
            )
        }
        SpotPricing::Oracle {
            ticks,
            tick_size,
            base_lot_decimals,
        } => (*ticks, *tick_size, *base_lot_decimals),
        SpotPricing::Unpriced => return Ok(None),
    };
    if ticks == 0 {
        return Ok(None);
    }
    // SDK spot_collateral_price: native units per base lot = 10^(decimals − base_lot_decimals).
    let diff = i64::from(asset.decimals) - i64::from(base_lot_decimals);
    let diff = u32::try_from(diff).map_err(|_| ReaderError::Identity {
        reason: format!(
            "spot asset {}: decimals {} < base_lot_decimals {base_lot_decimals}",
            asset.symbol, asset.decimals
        ),
    })?;
    let units_per_lot = pow10(diff)?;
    let price = ticks
        .checked_mul(tick_size)
        .ok_or_else(|| overflow(format!("spot {} price", asset.symbol)))?;
    let notional =
        notional_spot_collateral(QuoteLotsPerBaseLot::new(price), units_per_lot, balance).map_err(
            |e| ReaderError::Overflow {
                context: format!("spot {} notional: {e:?}", asset.symbol),
            },
        )?;
    Ok(Some(notional.as_inner()))
}

/// Decode every active trader from a raw snapshot.
pub fn decode_snapshot(raw: &RawSnapshot) -> Result<Snapshot, ReaderError> {
    let config = GlobalConfig::try_from_account_bytes(&raw.global_config)
        .map_err(decode_err("GlobalConfig"))?;
    if config.perp_asset_map_key() != raw.perp_asset_map_address.to_bytes() {
        return Err(ReaderError::Identity {
            reason: "GlobalConfig does not reference the PerpAssetMap in the snapshot".to_string(),
        });
    }
    let pam = PerpAssetMap::try_from_account_bytes(&raw.perp_asset_map)
        .map_err(decode_err("PerpAssetMap"))?;
    let markets = decode_markets(&pam)?;
    let spot_assets = decode_spot_assets(&config, &pam)?;
    let gti =
        GlobalTraderIndex::try_from_account_buffers(raw.gti.iter().map(|(_, d)| d.as_slice()))
            .map_err(decode_err("GlobalTraderIndex"))?;
    let atb =
        ActiveTraderBuffer::try_from_account_buffers(raw.atb.iter().map(|(_, d)| d.as_slice()))
            .map_err(decode_err("ActiveTraderBuffer"))?;

    let by_id: HashMap<u32, &Market> = markets.iter().map(|m| (m.asset_id, m)).collect();
    let spot_by_index: HashMap<u32, &SpotAsset> =
        spot_assets.iter().map(|s| (s.asset_index, s)).collect();

    let mut traders = Vec::with_capacity(gti.len());
    for (node, trader, state) in gti.iter_with_indices() {
        if !state.is_hot() {
            return Err(ReaderError::Identity {
                reason: format!("trader {trader} is in the GTI but not flagged hot"),
            });
        }
        if let Some(id) = atb
            .iter_entry_ids(node)
            .find(|id| !supported_entry(id.asset_id()))
        {
            return Err(ReaderError::Identity {
                reason: format!(
                    "trader {trader} has unsupported ATB entry {:#x}",
                    id.asset_id()
                ),
            });
        }
        let collateral = state.quote_lot_collateral.as_inner();
        let mut equity = i128::from(collateral);
        let mut positions = Vec::new();
        for (id, active) in atb.iter_positions(node) {
            let p = active.position;
            let base = p.base_lot_position.as_inner();
            let market = by_id
                .get(&id.asset_id())
                .ok_or_else(|| ReaderError::Identity {
                    reason: format!(
                        "trader {trader} holds perp asset {} missing from PerpAssetMap",
                        id.asset_id()
                    ),
                })?;
            let mark = i128::from(market.mark_quote_lots_per_base_lot()?);
            let notional = i128::from(base)
                .checked_mul(mark)
                .ok_or_else(|| overflow("notional"))?;
            let upnl = notional
                .checked_add(i128::from(p.virtual_quote_lot_position.as_inner()))
                .ok_or_else(|| overflow("upnl"))?;
            let funding_delta = i128::from(market.cumulative_funding_rate)
                .checked_sub(i128::from(p.cumulative_funding_snapshot.as_inner()))
                .ok_or_else(|| overflow("funding delta"))?;
            let funding = funding_delta
                .checked_mul(i128::from(base))
                .and_then(i128::checked_neg)
                .ok_or_else(|| overflow("unsettled funding"))?;
            equity = equity
                .checked_add(upnl)
                .and_then(|e| e.checked_add(funding))
                .ok_or_else(|| overflow("equity"))?;
            positions.push(Position {
                asset_id: market.asset_id,
                symbol: market.symbol.clone(),
                base_lots: base,
                base_lot_decimals: market.base_lot_decimals,
                notional_quote_lots: i64_of(notional, "notional")?,
                virtual_quote_lots: p.virtual_quote_lot_position.as_inner(),
                unrealized_pnl_quote_lots: i64_of(upnl, "upnl")?,
                unsettled_funding_quote_lots: i64_of(funding, "unsettled funding")?,
            });
        }
        let mut spot = Vec::new();
        let mut unpriced = Vec::new();
        for holding in atb
            .iter_spot_collaterals(node)
            .chain(atb.get_native_sol_collateral(node))
        {
            let asset =
                spot_by_index
                    .get(&holding.asset_index)
                    .ok_or_else(|| ReaderError::Identity {
                        reason: format!(
                            "trader {trader} holds spot asset {:#x} with no metadata",
                            holding.asset_index
                        ),
                    })?;
            let notional = spot_notional(asset, holding.balance, &by_id)?;
            if notional.is_none() && holding.balance != 0 {
                unpriced.push(holding.asset_index);
            }
            let value = notional.unwrap_or(0);
            equity = equity
                .checked_add(i128::from(value))
                .ok_or_else(|| overflow("equity + spot"))?;
            let exposure_symbol = match &asset.pricing {
                SpotPricing::Perp(id) => {
                    by_id.get(id).map(|m| m.symbol.clone()).ok_or_else(|| {
                        ReaderError::Identity {
                            reason: format!(
                                "spot asset {} is bound to unknown perp asset {id}",
                                asset.symbol
                            ),
                        }
                    })?
                }
                _ => asset.symbol.clone(),
            };
            spot.push(SpotHolding {
                asset_index: holding.asset_index,
                symbol: asset.symbol.clone(),
                balance: holding.balance,
                decimals: asset.decimals,
                exposure_symbol,
                notional_quote_lots: value,
                priced: notional.is_some(),
            });
        }
        traders.push(TraderSnapshot {
            trader,
            authority: None,
            gti_node: node,
            equity_quote_lots: i64_of(equity, "equity")?,
            collateral_quote_lots: collateral,
            positions,
            spot,
            unpriced_spot_assets: unpriced,
        });
    }
    Ok(Snapshot {
        context_slot: raw.context_slot,
        markets,
        spot_assets,
        traders,
        gti_capacity: gti.capacity(),
        atb_entries: atb.len(),
    })
}
