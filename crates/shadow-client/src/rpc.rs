//! Blocking RPC helpers: load keypairs, send instructions, read program accounts.
//! Keypairs are read from file paths; secret bytes are never printed or logged.

use solana_commitment_config::CommitmentConfig;
use solana_keypair::{read_keypair_file, Keypair};
use solana_rpc_client::rpc_client::RpcClient;
use solana_rpc_client_api::config::{RpcAccountInfoConfig, RpcProgramAccountsConfig};
use solana_rpc_client_api::filter::{Memcmp, RpcFilterType};
use solana_signer::Signer;
use solana_transaction::Transaction;

use crate::{discriminator, AccountKind, ClientError, Instruction, Pubkey, Result, PROGRAM_ID};

/// Default RPC: public Solana devnet.
pub const DEVNET_URL: &str = "https://api.devnet.solana.com";

pub fn client(url: &str) -> RpcClient {
    RpcClient::new_with_commitment(url.to_string(), CommitmentConfig::confirmed())
}

/// Reads a Solana CLI keypair file. Errors name the path only.
pub fn load_keypair(path: &str) -> Result<Keypair> {
    let expanded = expand_home(path);
    read_keypair_file(&expanded).map_err(|e| ClientError::Keypair {
        path: expanded,
        detail: e.to_string(),
    })
}

fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => path.to_string(),
    }
}

/// Signs with `payer` (fee payer, first signer) and `others`, sends and waits for
/// `confirmed`. Returns the transaction signature as base58.
pub fn send(rpc: &RpcClient, ixs: &[Instruction], payer: &Keypair, others: &[&Keypair]) -> Result<String> {
    let blockhash = rpc.get_latest_blockhash().map_err(|e| ClientError::Rpc(e.to_string()))?;
    let mut signers: Vec<&Keypair> = Vec::with_capacity(1 + others.len());
    signers.push(payer);
    signers.extend_from_slice(others);
    let tx = Transaction::new_signed_with_payer(ixs, Some(&payer.pubkey()), &signers, blockhash);
    let sig = rpc
        .send_and_confirm_transaction(&tx)
        .map_err(|e| ClientError::Rpc(e.to_string()))?;
    Ok(sig.to_string())
}

/// Account data, or `None` when the account does not exist.
pub fn account_data(rpc: &RpcClient, key: &Pubkey) -> Result<Option<Vec<u8>>> {
    let resp = rpc
        .get_account_with_commitment(key, CommitmentConfig::confirmed())
        .map_err(|e| ClientError::Rpc(e.to_string()))?;
    Ok(resp.value.map(|a| a.data))
}

/// All program accounts of one kind (memcmp on the 8-byte discriminator).
pub fn program_accounts(rpc: &RpcClient, kind: AccountKind) -> Result<Vec<(Pubkey, Vec<u8>)>> {
    let cfg = RpcProgramAccountsConfig {
        filters: Some(vec![RpcFilterType::Memcmp(Memcmp::new_raw_bytes(
            0,
            discriminator(kind).to_vec(),
        ))]),
        account_config: RpcAccountInfoConfig {
            encoding: Some(solana_rpc_client_api::config::UiAccountEncoding::Base64),
            commitment: Some(CommitmentConfig::confirmed()),
            ..RpcAccountInfoConfig::default()
        },
        ..RpcProgramAccountsConfig::default()
    };
    // The non-deprecated `get_program_ui_accounts_with_config` returns encoded UI
    // accounts; this one returns raw bytes, which the decoders need.
    #[allow(deprecated)]
    let accs = rpc
        .get_program_accounts_with_config(&PROGRAM_ID, cfg)
        .map_err(|e| ClientError::Rpc(e.to_string()))?;
    Ok(accs.into_iter().map(|(k, a)| (k, a.data)).collect())
}
