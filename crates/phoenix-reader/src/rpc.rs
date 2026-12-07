//! Minimal Solana JSON-RPC client: `getMultipleAccounts` with base64 data.
//!
//! One `getMultipleAccounts` call is served from one bank, so all accounts in
//! one call come from the same slot. The Phoenix SDK relies on the same
//! property (`phoenix-rise-core` 0.14.0, `trader_snapshot.rs`,
//! `AccountSnapshotFetcher for RpcClient`), and caps one call at 100 accounts.

use base64::Engine;
use serde_json::{json, Value};
use solana_pubkey::Pubkey;

use crate::ReaderError;

/// Largest account batch one `getMultipleAccounts` call accepts.
pub const MAX_ACCOUNTS_PER_CALL: usize = 100;

/// Default mainnet RPC. Override with the `SOLANA_MAINNET_RPC` env var.
pub const DEFAULT_RPC_URL: &str = "https://api.mainnet-beta.solana.com";

/// Env var that overrides [`DEFAULT_RPC_URL`].
pub const RPC_ENV: &str = "SOLANA_MAINNET_RPC";

/// RPC URL from `SOLANA_MAINNET_RPC`, or the public mainnet RPC.
pub fn rpc_url_from_env() -> String {
    match std::env::var(RPC_ENV) {
        Ok(url) if !url.trim().is_empty() => url,
        _ => DEFAULT_RPC_URL.to_string(),
    }
}

/// Raw account as served by the RPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcAccount {
    pub owner: Pubkey,
    pub data: Vec<u8>,
}

/// Accounts from one `getMultipleAccounts` call, in request order.
#[derive(Debug, Clone)]
pub struct AccountBatch {
    pub context_slot: u64,
    pub accounts: Vec<Option<RpcAccount>>,
}

/// Blocking JSON-RPC client.
pub struct RpcClient {
    url: String,
    http: reqwest::blocking::Client,
}

impl RpcClient {
    pub fn new(url: impl Into<String>) -> Result<Self, ReaderError> {
        let http = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|source| ReaderError::Http {
                context: "build HTTP client".to_string(),
                source,
            })?;
        Ok(Self {
            url: url.into(),
            http,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Fetch up to [`MAX_ACCOUNTS_PER_CALL`] accounts in one call, at
    /// `confirmed` commitment. `min_context_slot` rejects a lagging node.
    pub fn get_multiple_accounts(
        &self,
        addresses: &[Pubkey],
        min_context_slot: Option<u64>,
    ) -> Result<AccountBatch, ReaderError> {
        if addresses.len() > MAX_ACCOUNTS_PER_CALL {
            return Err(ReaderError::TooManyAccounts {
                count: addresses.len(),
                maximum: MAX_ACCOUNTS_PER_CALL,
            });
        }
        let keys: Vec<String> = addresses.iter().map(Pubkey::to_string).collect();
        let mut config = json!({ "encoding": "base64", "commitment": "confirmed" });
        if let (Some(slot), Some(map)) = (min_context_slot, config.as_object_mut()) {
            map.insert("minContextSlot".to_string(), json!(slot));
        }
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getMultipleAccounts",
            "params": [keys, config],
        });
        let response = self
            .http
            .post(&self.url)
            .json(&body)
            .send()
            .map_err(|source| ReaderError::Http {
                context: format!("getMultipleAccounts ({} accounts)", addresses.len()),
                source,
            })?;
        let status = response.status();
        let text = response.text().map_err(|source| ReaderError::Http {
            context: "read getMultipleAccounts body".to_string(),
            source,
        })?;
        if !status.is_success() {
            return Err(ReaderError::RpcStatus {
                status: status.as_u16(),
                body: truncate(&text, 500),
            });
        }
        let value: Value = serde_json::from_str(&text).map_err(|e| ReaderError::BadResponse {
            context: format!("getMultipleAccounts body is not JSON: {e}"),
        })?;
        parse_multiple_accounts(&value, addresses.len())
    }
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_string(),
    }
}

fn bad(context: impl Into<String>) -> ReaderError {
    ReaderError::BadResponse {
        context: context.into(),
    }
}

/// Parse a `getMultipleAccounts` JSON-RPC response.
pub(crate) fn parse_multiple_accounts(
    value: &Value,
    expected: usize,
) -> Result<AccountBatch, ReaderError> {
    if let Some(error) = value.get("error") {
        return Err(ReaderError::Rpc {
            method: "getMultipleAccounts",
            error: error.to_string(),
        });
    }
    let result = value.get("result").ok_or_else(|| bad("missing result"))?;
    let context_slot = result
        .pointer("/context/slot")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad("missing result.context.slot"))?;
    let items = result
        .get("value")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("missing result.value array"))?;
    if items.len() != expected {
        return Err(bad(format!(
            "requested {expected} accounts, RPC returned {}",
            items.len()
        )));
    }
    let engine = base64::engine::general_purpose::STANDARD;
    let accounts = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            if item.is_null() {
                return Ok(None);
            }
            let owner_str = item
                .get("owner")
                .and_then(Value::as_str)
                .ok_or_else(|| bad(format!("account {i}: missing owner")))?;
            let owner: Pubkey = owner_str
                .parse()
                .map_err(|e| bad(format!("account {i}: owner {owner_str:?}: {e}")))?;
            let data = item
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| bad(format!("account {i}: data is not [string, encoding]")))?;
            match (
                data.first().and_then(Value::as_str),
                data.get(1).and_then(Value::as_str),
            ) {
                (Some(b64), Some("base64")) => {
                    let bytes = engine
                        .decode(b64)
                        .map_err(|e| bad(format!("account {i}: base64: {e}")))?;
                    Ok(Some(RpcAccount { owner, data: bytes }))
                }
                _ => Err(bad(format!("account {i}: data encoding is not base64"))),
            }
        })
        .collect::<Result<Vec<_>, ReaderError>>()?;
    Ok(AccountBatch {
        context_slot,
        accounts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_accounts_nulls_and_errors() {
        let ok = json!({"jsonrpc":"2.0","id":1,"result":{"context":{"slot":7},"value":[
            null,
            {"owner":"11111111111111111111111111111111","data":["AQID","base64"],"lamports":1}
        ]}});
        let batch = parse_multiple_accounts(&ok, 2).unwrap();
        assert_eq!(batch.context_slot, 7);
        assert!(batch.accounts[0].is_none());
        assert_eq!(batch.accounts[1].as_ref().unwrap().data, vec![1, 2, 3]);
        assert!(parse_multiple_accounts(&ok, 3).is_err());

        let err = json!({"jsonrpc":"2.0","id":1,"error":{"code":-32016,"message":"Minimum context slot has not been reached"}});
        let e = parse_multiple_accounts(&err, 1).unwrap_err();
        assert!(e.to_string().contains("Minimum context slot"), "{e}");
    }
}
