//! phoenix-reader: real Phoenix perps mainnet trader data → Shadow weights.
//!
//! Data path (all on-chain, no Phoenix HTTP API):
//! 1. GlobalConfig PDA → PerpAssetMap address, GTI and ATB header addresses.
//! 2. GTI and ATB arena PDAs, counted from their headers.
//! 3. One `getMultipleAccounts` call for all of them (one slot).
//! 4. Decode with `phoenix-rise` 0.14.0 account views; compute equity (see
//!    [`decode`]) and positions per active trader.
//! 5. [`weights_bps`] turns a trader into `[SOL, BTC, ETH]` weights in bps.
//!
//! Prices for weights are an input. Shadow's switchable price source
//! (`price-feed`, Pyth by default) supplies them; this crate does not pick one.

pub mod decode;
pub mod net_exposure;
pub mod raw;
pub mod rpc;
pub mod weights;

use solana_pubkey::Pubkey;

pub use decode::{
    decode_snapshot, Market, Position, Snapshot, SpotAsset, SpotHolding, SpotPricing,
    TraderSnapshot,
};
pub use net_exposure::{
    fetch_candidate_authorities, net_exposure_bps, net_exposure_candidates,
    rank_top_by_net_exposure, ExposureCandidate, ExposureFilter, ExposureMember,
    DEMO_MIN_EQUITY_QUOTE_LOTS, DEMO_MIN_NET_EXPOSURE_BPS,
};
pub use raw::{
    fetch_raw, load_fixture, save_fixture, RawSnapshot, PHOENIX_GLOBAL_CONFIGURATION,
    PHOENIX_PROGRAM_ID,
};
pub use rpc::{rpc_url_from_env, RpcClient, DEFAULT_RPC_URL, RPC_ENV};
pub use weights::{
    phoenix_mark_prices_1e8, rank_top_by_equity, rank_top_by_open_size,
    rank_top_by_tracked_open_size, weights_bps,
};

/// Number of index assets. Same as `index_math::ASSETS`.
pub const ASSETS: usize = 3;

/// Index assets, in weight order. Same order as PLAN.md (`[SOL, BTC, ETH]`).
pub const TRACKED_SYMBOLS: [&str; ASSETS] = ["SOL", "BTC", "ETH"];

/// Weights in basis points (10_000 = 1x), `[SOL, BTC, ETH]`.
///
/// Same shape and scale as `index_math::Weights` (`[i32; ASSETS]`). This crate
/// does not depend on `index-math`; the keeper passes the array through.
pub type Weights = [i32; ASSETS];

#[derive(Debug, thiserror::Error)]
pub enum ReaderError {
    #[error("HTTP error ({context}): {source}")]
    Http {
        context: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("RPC returned HTTP {status}: {body}")]
    RpcStatus { status: u16, body: String },
    #[error("RPC {method} error: {error}")]
    Rpc { method: &'static str, error: String },
    #[error("bad RPC response: {context}")]
    BadResponse { context: String },
    #[error("{count} accounts exceed the {maximum}-account limit of one call")]
    TooManyAccounts { count: usize, maximum: usize },
    #[error("account {address} does not exist")]
    MissingAccount { address: Pubkey },
    #[error("account {address} is owned by {owner}, expected {expected}")]
    WrongOwner {
        address: Pubkey,
        owner: Pubkey,
        expected: Pubkey,
    },
    #[error("cannot decode {account}: {source}")]
    Decode {
        account: String,
        #[source]
        source: phoenix_rise::accounts::PhoenixAccountDecodeError,
    },
    #[error("{account} arena count changed from {discovered} to {actual}; retry")]
    ArenaCountChanged {
        account: &'static str,
        discovered: u16,
        actual: u16,
    },
    #[error("inconsistent Phoenix state: {reason}")]
    Identity { reason: String },
    #[error("arithmetic overflow: {context}")]
    Overflow { context: String },
    #[error("price for {asset} is zero or missing")]
    ZeroPrice { asset: &'static str },
    #[error("market {symbol} has a zero mark price but is needed for valuation")]
    ZeroMark { symbol: String },
    #[error("market {symbol} not found in PerpAssetMap")]
    MissingMarket { symbol: &'static str },
    #[error("trader {trader}: {asset} weight {bps} bps does not fit i32")]
    WeightOverflow {
        trader: Pubkey,
        asset: &'static str,
        bps: i128,
    },
    #[error("trader {trader} passes the ranking filter but has no authority; fetch it first")]
    MissingAuthority { trader: Pubkey },
    #[error("fixture {path}: {reason}")]
    Fixture { path: String, reason: String },
}

/// Fetch and decode every active Phoenix trader from mainnet.
pub fn fetch_snapshot(rpc_url: &str) -> Result<Vec<TraderSnapshot>, ReaderError> {
    Ok(fetch_full(rpc_url)?.1.traders)
}

/// Like [`fetch_snapshot`], but also returns the raw bytes and markets.
pub fn fetch_full(rpc_url: &str) -> Result<(RawSnapshot, Snapshot), ReaderError> {
    let rpc = RpcClient::new(rpc_url)?;
    let raw = fetch_raw(&rpc, &PHOENIX_PROGRAM_ID)?;
    let snapshot = decode_snapshot(&raw)?;
    Ok((raw, snapshot))
}

/// Read a trader account's authority (wallet) and verify the account.
///
/// Checks, as the SDK's `build_trader_snapshot` does: header key equals the
/// address, and the address equals PDA
/// `["trader", authority, [pda_index, subaccount_index]]`.
pub fn authority_from_trader_account(
    trader: &Pubkey,
    data: &[u8],
    program: &Pubkey,
) -> Result<Pubkey, ReaderError> {
    let header = phoenix_rise::accounts::trader::TraderHeader::try_read_from_account_bytes(data)
        .map_err(|source| ReaderError::Decode {
            account: format!("Trader {trader}"),
            source,
        })?;
    let derived = Pubkey::find_program_address(
        &[
            b"trader",
            &header.authority,
            &[header.trader_pda_index, header.trader_subaccount_index],
        ],
        program,
    )
    .0;
    if header.key != trader.to_bytes() || derived != *trader {
        return Err(ReaderError::Identity {
            reason: format!("trader {trader}: key or authority seeds do not match the address"),
        });
    }
    Ok(Pubkey::new_from_array(header.authority))
}

/// Fill `authority` for the given traders by reading their trader accounts.
/// Returns the raw trader account bytes, keyed by trader, for fixtures.
pub fn fetch_authorities(
    rpc: &RpcClient,
    traders: &mut [TraderSnapshot],
) -> Result<Vec<(Pubkey, Vec<u8>)>, ReaderError> {
    let mut raw = Vec::with_capacity(traders.len());
    for chunk in traders.chunks_mut(rpc::MAX_ACCOUNTS_PER_CALL) {
        let keys: Vec<Pubkey> = chunk.iter().map(|t| t.trader).collect();
        let batch = rpc.get_multiple_accounts(&keys, None)?;
        for (t, account) in chunk.iter_mut().zip(batch.accounts) {
            let account = account.ok_or(ReaderError::MissingAccount { address: t.trader })?;
            if account.owner != PHOENIX_PROGRAM_ID {
                return Err(ReaderError::WrongOwner {
                    address: t.trader,
                    owner: account.owner,
                    expected: PHOENIX_PROGRAM_ID,
                });
            }
            t.authority = Some(authority_from_trader_account(
                &t.trader,
                &account.data,
                &PHOENIX_PROGRAM_ID,
            )?);
            raw.push((t.trader, account.data));
        }
    }
    Ok(raw)
}
