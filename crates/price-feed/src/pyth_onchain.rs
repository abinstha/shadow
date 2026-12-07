//! Pyth push-oracle price feed accounts on Solana mainnet, read over RPC.
//!
//! Layout source: `pyth-solana-receiver-sdk` 2.0.0 `src/price_update.rs`
//! (`PriceUpdateV2`) and `pythnet-sdk` 3.0.0 `src/messages.rs`
//! (`PriceFeedMessage`). Borsh encoding, little endian:
//!
//! ```text
//! 0   [u8; 8]  anchor discriminator = sha256("account:PriceUpdateV2")[..8]
//! 8   [u8; 32] write_authority
//! 40  u8       verification_level tag: 0 = Partial { num_signatures: u8 }, 1 = Full
//! 41  (u8)     num_signatures, only when the tag is 0
//! +0  [u8; 32] feed_id
//! +32 i64      price
//! +40 u64      conf
//! +48 i32      exponent
//! +52 i64      publish_time
//! +60 i64      prev_publish_time
//! +68 i64      ema_price
//! +76 u64      ema_conf
//! +84 u64      posted_slot
//! ```
//!
//! Account addresses are the push-oracle PDAs with seeds
//! `[shard_id.to_le_bytes(), feed_id]` (shard 0) under program
//! `pythWSnswVUd12oZpeFP8e9CVaEqJg25g1Vtc2biRsT`; a unit test re-derives them.
//! The accounts are owned by the receiver program
//! `rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ`.

use base64::Engine;
use serde::Deserialize;

use crate::convert::pyth_to_1e8;
use crate::{read_body, PriceError, PriceSource, Quote, ASSETS, ASSET_SYMBOLS};

pub const NAME: &str = "pyth-onchain";
pub const DEFAULT_RPC_URL: &str = "https://api.mainnet-beta.solana.com";

/// Owner of every `PriceUpdateV2` account (Pyth Solana Receiver program).
pub const RECEIVER_PROGRAM_ID: &str = "rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ";
/// Program whose PDAs are the sponsored price feed accounts.
pub const PUSH_ORACLE_PROGRAM_ID: &str = "pythWSnswVUd12oZpeFP8e9CVaEqJg25g1Vtc2biRsT";
/// Shard used for the feed account PDAs.
pub const SHARD_ID: u16 = 0;

/// `sha256("account:PriceUpdateV2")[..8]`.
pub const PRICE_UPDATE_V2_DISCRIMINATOR: [u8; 8] = [0x22, 0xf1, 0x23, 0x63, 0x9d, 0x7e, 0xf4, 0xcd];

/// Pyth feed IDs, in `[SOL, BTC, ETH]` order (hex, no `0x`).
pub const FEED_IDS_HEX: [&str; ASSETS] = [
    "ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d",
    "e62df6c8b4a85fe1a67db44dc12de5db330f7ac66b72dc658afedf0f4a415b43",
    "ff61491a931112ddf1bd8147cd1b641375f79f5825126d665480874634fd0ace",
];

/// Price feed account addresses (shard 0), in `[SOL, BTC, ETH]` order.
pub const FEED_ACCOUNTS: [&str; ASSETS] = [
    "7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE",
    "4cSM2e6rvbGQUFiJbqytoVMi5GgghSMr8LwVrT9VPSPo",
    "42amVS4KgzR9rA28tkVYqVXjq9Qa8dcZQMbH5EYFX6XC",
];

/// Decoded `PriceUpdateV2` account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceUpdateV2 {
    /// `None` = Full; `Some(n)` = Partial with `n` guardian signatures.
    pub partial_signatures: Option<u8>,
    pub feed_id: [u8; 32],
    pub price: i64,
    pub conf: u64,
    pub exponent: i32,
    pub publish_time: i64,
    pub prev_publish_time: i64,
    pub posted_slot: u64,
}

#[derive(Debug, Clone)]
pub struct PythOnchain {
    rpc_url: String,
    client: reqwest::Client,
}

impl PythOnchain {
    pub fn new(rpc_url: String) -> Result<Self, PriceError> {
        Ok(Self {
            rpc_url,
            client: crate::http_client(NAME)?,
        })
    }

    pub fn rpc_url(&self) -> &str {
        &self.rpc_url
    }
}

impl PriceSource for PythOnchain {
    async fn latest(&self) -> Result<[Quote; ASSETS], PriceError> {
        // One getMultipleAccounts call: all three accounts from the same slot.
        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getMultipleAccounts",
            "params": [FEED_ACCOUNTS, {"encoding": "base64", "commitment": "confirmed"}],
        });
        let resp = self.client.post(&self.rpc_url).json(&request).send().await;
        let body = read_body(NAME, &self.rpc_url, resp).await?;
        parse_rpc_response(&body)
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

#[derive(Deserialize)]
struct RpcResponse {
    result: Option<RpcResult>,
    error: Option<RpcErrorBody>,
}

#[derive(Deserialize)]
struct RpcErrorBody {
    code: i64,
    message: String,
}

#[derive(Deserialize)]
struct RpcResult {
    value: Vec<Option<RpcAccount>>,
}

#[derive(Deserialize)]
struct RpcAccount {
    data: (String, String),
    owner: String,
}

fn parse_err(detail: impl Into<String>) -> PriceError {
    PriceError::Parse {
        source_name: NAME,
        detail: detail.into(),
    }
}

/// Parse a `getMultipleAccounts` JSON-RPC response for [`FEED_ACCOUNTS`].
pub fn parse_rpc_response(body: &str) -> Result<[Quote; ASSETS], PriceError> {
    let resp: RpcResponse =
        serde_json::from_str(body).map_err(|e| parse_err(format!("json-rpc body: {e}")))?;
    if let Some(err) = resp.error {
        return Err(PriceError::Rpc {
            source_name: NAME,
            code: err.code,
            message: err.message,
        });
    }
    let result = resp
        .result
        .ok_or_else(|| parse_err("json-rpc body has neither result nor error"))?;
    if result.value.len() != ASSETS {
        return Err(parse_err(format!(
            "expected {ASSETS} accounts, got {}",
            result.value.len()
        )));
    }
    let mut quotes = [Quote {
        price_1e8: 0,
        publish_time: 0,
        source: NAME,
    }; ASSETS];
    for (i, account) in result.value.into_iter().enumerate() {
        let asset = ASSET_SYMBOLS[i];
        let address = FEED_ACCOUNTS[i];
        let account =
            account.ok_or_else(|| parse_err(format!("{asset}: account {address} not found")))?;
        if account.owner != RECEIVER_PROGRAM_ID {
            return Err(parse_err(format!(
                "{asset}: account {address} owner {} != {RECEIVER_PROGRAM_ID}",
                account.owner
            )));
        }
        if account.data.1 != "base64" {
            return Err(parse_err(format!(
                "{asset}: data encoding {:?}, expected base64",
                account.data.1
            )));
        }
        let data = base64::engine::general_purpose::STANDARD
            .decode(account.data.0.as_bytes())
            .map_err(|e| parse_err(format!("{asset}: base64 data: {e}")))?;
        let expected = feed_id(i)?;
        let update = decode_price_update_v2(asset, &data, &expected)?;
        quotes[i] = Quote {
            price_1e8: pyth_to_1e8(asset, update.price, update.conf, update.exponent)?,
            publish_time: update.publish_time,
            source: NAME,
        };
    }
    Ok(quotes)
}

fn feed_id(i: usize) -> Result<[u8; 32], PriceError> {
    let hex_id = FEED_IDS_HEX
        .get(i)
        .ok_or_else(|| parse_err(format!("no feed id for asset index {i}")))?;
    let mut out = [0u8; 32];
    hex::decode_to_slice(hex_id, &mut out).map_err(|e| parse_err(format!("feed id hex: {e}")))?;
    Ok(out)
}

/// Decode and validate a `PriceUpdateV2` account. Rejects a wrong
/// discriminator, a feed id other than `expected_feed_id`, and partially
/// verified updates.
pub fn decode_price_update_v2(
    asset: &'static str,
    data: &[u8],
    expected_feed_id: &[u8; 32],
) -> Result<PriceUpdateV2, PriceError> {
    let mut r = Reader {
        data,
        pos: 0,
        asset,
    };
    let disc: [u8; 8] = r.array()?;
    if disc != PRICE_UPDATE_V2_DISCRIMINATOR {
        return Err(parse_err(format!(
            "{asset}: discriminator {} is not PriceUpdateV2",
            hex::encode(disc)
        )));
    }
    let _write_authority: [u8; 32] = r.array()?;
    let partial_signatures = match r.array::<1>()?[0] {
        0 => Some(r.array::<1>()?[0]),
        1 => None,
        tag => {
            return Err(parse_err(format!(
                "{asset}: unknown verification_level tag {tag}"
            )))
        }
    };
    if let Some(n) = partial_signatures {
        return Err(parse_err(format!(
            "{asset}: price update only partially verified ({n} guardian signatures); need Full"
        )));
    }
    let feed_id: [u8; 32] = r.array()?;
    if &feed_id != expected_feed_id {
        return Err(parse_err(format!(
            "{asset}: feed id {} != expected {}",
            hex::encode(feed_id),
            hex::encode(expected_feed_id)
        )));
    }
    let price = i64::from_le_bytes(r.array()?);
    let conf = u64::from_le_bytes(r.array()?);
    let exponent = i32::from_le_bytes(r.array()?);
    let publish_time = i64::from_le_bytes(r.array()?);
    let prev_publish_time = i64::from_le_bytes(r.array()?);
    let _ema_price = i64::from_le_bytes(r.array()?);
    let _ema_conf = u64::from_le_bytes(r.array()?);
    let posted_slot = u64::from_le_bytes(r.array()?);
    Ok(PriceUpdateV2 {
        partial_signatures,
        feed_id,
        price,
        conf,
        exponent,
        publish_time,
        prev_publish_time,
        posted_slot,
    })
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    asset: &'static str,
}

impl Reader<'_> {
    fn array<const N: usize>(&mut self) -> Result<[u8; N], PriceError> {
        let end = self
            .pos
            .checked_add(N)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| {
                parse_err(format!(
                    "{}: account data too short: need {N} bytes at offset {}, have {}",
                    self.asset,
                    self.pos,
                    self.data.len()
                ))
            })?;
        let mut out = [0u8; N];
        out.copy_from_slice(&self.data[self.pos..end]);
        self.pos = end;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_address::Address;
    use std::str::FromStr;

    const FIXTURE: &str = include_str!("../fixtures/pyth_onchain_get_multiple_accounts.json");

    #[test]
    fn fixture_parses_to_expected_quotes() {
        let q = parse_rpc_response(FIXTURE).unwrap();
        assert_eq!(q[0].price_1e8, FIXTURE_PRICES[0]);
        assert_eq!(q[1].price_1e8, FIXTURE_PRICES[1]);
        assert_eq!(q[2].price_1e8, FIXTURE_PRICES[2]);
        assert_eq!(
            [q[0].publish_time, q[1].publish_time, q[2].publish_time],
            FIXTURE_PUBLISH_TIMES
        );
        assert!(q.iter().all(|x| x.source == "pyth-onchain"));
    }

    // Values decoded from the saved mainnet response (slot 477672675, Dec 5 2026).
    // All three feeds use expo -8, so price_1e8 equals the raw Pyth price.
    const FIXTURE_PRICES: [u64; ASSETS] = [5_764_524_863, 4_445_630_000_000, 132_676_192_530];
    const FIXTURE_PUBLISH_TIMES: [i64; ASSETS] = [1_796_451_366, 1_796_450_757, 1_796_425_680];

    #[test]
    fn feed_accounts_are_push_oracle_pdas() {
        let program = Address::from_str(PUSH_ORACLE_PROGRAM_ID).unwrap();
        for i in 0..ASSETS {
            let id = feed_id(i).unwrap();
            let (pda, _bump) =
                Address::find_program_address(&[&SHARD_ID.to_le_bytes(), &id], &program);
            assert_eq!(pda.to_string(), FEED_ACCOUNTS[i], "{}", ASSET_SYMBOLS[i]);
        }
    }

    #[test]
    fn discriminator_matches_anchor_rule() {
        use sha2::{Digest, Sha256};
        let h = Sha256::digest(b"account:PriceUpdateV2");
        assert_eq!(&h[..8], &PRICE_UPDATE_V2_DISCRIMINATOR);
    }

    fn sample_account(tag: &[u8], price: i64, conf: u64, expo: i32) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&PRICE_UPDATE_V2_DISCRIMINATOR);
        d.extend_from_slice(&[7u8; 32]);
        d.extend_from_slice(tag);
        d.extend_from_slice(&feed_id(0).unwrap());
        d.extend_from_slice(&price.to_le_bytes());
        d.extend_from_slice(&conf.to_le_bytes());
        d.extend_from_slice(&expo.to_le_bytes());
        d.extend_from_slice(&1_000i64.to_le_bytes());
        d.extend_from_slice(&999i64.to_le_bytes());
        d.extend_from_slice(&price.to_le_bytes());
        d.extend_from_slice(&conf.to_le_bytes());
        d.extend_from_slice(&42u64.to_le_bytes());
        d.push(0); // account is allocated with LEN = 134; Full uses 133 bytes
        d
    }

    #[test]
    fn decode_full_update() {
        let d = sample_account(&[1], 5_000_000_000, 1, -8);
        assert_eq!(d.len(), 134);
        let u = decode_price_update_v2("SOL/USD", &d, &feed_id(0).unwrap()).unwrap();
        assert_eq!(u.partial_signatures, None);
        assert_eq!((u.price, u.conf, u.exponent), (5_000_000_000, 1, -8));
        assert_eq!(
            (u.publish_time, u.prev_publish_time, u.posted_slot),
            (1_000, 999, 42)
        );
    }

    #[test]
    fn reject_partial_wrong_feed_wrong_disc_short() {
        let d = sample_account(&[0, 5], 5_000_000_000, 1, -8);
        let e = decode_price_update_v2("SOL/USD", &d, &feed_id(0).unwrap()).unwrap_err();
        assert!(e.to_string().contains("partially verified"), "{e}");

        let d = sample_account(&[1], 5_000_000_000, 1, -8);
        let e = decode_price_update_v2("BTC/USD", &d, &feed_id(1).unwrap()).unwrap_err();
        assert!(e.to_string().contains("feed id"), "{e}");

        let mut d = sample_account(&[1], 5_000_000_000, 1, -8);
        d[0] ^= 1;
        let e = decode_price_update_v2("SOL/USD", &d, &feed_id(0).unwrap()).unwrap_err();
        assert!(e.to_string().contains("discriminator"), "{e}");

        let d = sample_account(&[1], 5_000_000_000, 1, -8);
        let e = decode_price_update_v2("SOL/USD", &d[..100], &feed_id(0).unwrap()).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");

        let d = sample_account(&[2], 5_000_000_000, 1, -8);
        let e = decode_price_update_v2("SOL/USD", &d, &feed_id(0).unwrap()).unwrap_err();
        assert!(e.to_string().contains("verification_level"), "{e}");
    }

    #[test]
    fn rpc_error_and_missing_account_surface() {
        let e = parse_rpc_response(
            r#"{"jsonrpc":"2.0","error":{"code":-32005,"message":"busy"},"id":1}"#,
        )
        .unwrap_err();
        assert!(matches!(e, PriceError::Rpc { code: -32005, .. }), "{e}");
        let e = parse_rpc_response(
            r#"{"jsonrpc":"2.0","result":{"context":{"slot":1},"value":[null,null,null]},"id":1}"#,
        )
        .unwrap_err();
        assert!(e.to_string().contains("not found"), "{e}");
    }

    #[test]
    fn wide_confidence_in_fixture_is_rejected() {
        // Rewrite the SOL account in the fixture with conf = 1% of price.
        let mut v: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        let d = sample_account(&[1], 5_000_000_000, 50_000_000, -8);
        v["result"]["value"][0]["data"][0] =
            serde_json::Value::String(base64::engine::general_purpose::STANDARD.encode(d));
        let e = parse_rpc_response(&v.to_string()).unwrap_err();
        assert!(
            matches!(
                e,
                PriceError::ConfidenceTooWide {
                    asset: "SOL/USD",
                    ..
                }
            ),
            "{e}"
        );
    }
}
