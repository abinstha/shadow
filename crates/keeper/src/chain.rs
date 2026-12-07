//! The Shadow program on devnet, behind a small trait so the submit loop can
//! be tested against a fake chain.
//!
//! [`RpcChain`] builds instructions with `shadow-client` (same Anchor types as
//! the deployed program), signs with keypairs loaded from paths (secret bytes
//! are never printed), and confirms at `confirmed` commitment.

use std::path::Path;

use index_math::{Weights, ASSETS};
use shadow::constants::UNIVERSE_MAX;
use shadow::state::{ComboPosition, ComboRound, Config, Feed, IndexAccount, Position, Round};
use shadow_client::rpc as srpc;
use shadow_client::{AccountKind, Instruction};
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_rpc_client::rpc_client::RpcClient;
use solana_rpc_client_api::client_error::{Error as ClientError, ErrorKind};
use solana_rpc_client_api::request::{RpcError, RpcResponseErrorData};
use solana_signer::Signer;
use solana_transaction::Transaction;

use crate::error::KeeperError;

/// Attempts per transaction. Only a transaction that did not land (expired
/// blockhash, RPC transport error) is sent again, with a new blockhash.
pub const MAX_SEND_ATTEMPTS: u32 = 3;

/// Clock sysvar. Its `unix_timestamp` (bytes 32..40) is the program's `now`.
pub const CLOCK_SYSVAR: Pubkey =
    Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");

/// One program call the keeper makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tx {
    /// Admin only.
    CreateIndex {
        id: u64,
        members: Vec<Pubkey>,
    },
    /// Keeper only.
    PostStep {
        index_id: u64,
        step_ts: i64,
        weights: Weights,
        prices: [u64; ASSETS],
        publish_times: [i64; ASSETS],
    },
    /// Keeper only (the keeper pays the Round account's rent).
    OpenRound {
        index_id: u64,
        start_ts: i64,
        duration_secs: u32,
    },
    /// Permissionless; the keeper pays the fee.
    StartRound {
        index_id: u64,
        start_ts: i64,
    },
    SettleRound {
        index_id: u64,
        start_ts: i64,
    },
    ExpireRound {
        index_id: u64,
        start_ts: i64,
    },
    /// Keeper only: one combo feed step (prices and every universe slot's weights).
    PostFeed {
        step_ts: i64,
        prices: [u64; ASSETS],
        publish_times: [i64; ASSETS],
        /// Boxed: 240 bytes would make every `Tx` that large.
        weights: Box<[Weights; UNIVERSE_MAX]>,
    },
    /// Anyone; the keeper pays the ComboRound rent for preset rounds.
    OpenComboRound {
        members: Vec<u8>,
        start_ts: i64,
        duration_secs: u32,
    },
    /// Permissionless; the keeper pays the fee.
    StartComboRound {
        round: Pubkey,
    },
    SettleComboRound {
        round: Pubkey,
    },
    ExpireComboRound {
        round: Pubkey,
    },
}

impl Tx {
    /// Short name for logs, e.g. `post_step(1, 1796485860)`.
    pub fn label(&self) -> String {
        match self {
            Tx::CreateIndex { id, members } => {
                format!("create_index({id}, {} members)", members.len())
            }
            Tx::PostStep {
                index_id, step_ts, ..
            } => format!("post_step({index_id}, {step_ts})"),
            Tx::OpenRound {
                index_id,
                start_ts,
                duration_secs,
            } => format!("open_round({index_id}, {start_ts}, {duration_secs}s)"),
            Tx::StartRound { index_id, start_ts } => format!("start_round({index_id}, {start_ts})"),
            Tx::SettleRound { index_id, start_ts } => {
                format!("settle_round({index_id}, {start_ts})")
            }
            Tx::ExpireRound { index_id, start_ts } => {
                format!("expire_round({index_id}, {start_ts})")
            }
            Tx::PostFeed { step_ts, .. } => format!("post_feed({step_ts})"),
            Tx::OpenComboRound {
                members,
                start_ts,
                duration_secs,
            } => format!("open_combo_round({members:?}, {start_ts}, {duration_secs}s)"),
            Tx::StartComboRound { round } => format!("start_combo_round({round})"),
            Tx::SettleComboRound { round } => format!("settle_combo_round({round})"),
            Tx::ExpireComboRound { round } => format!("expire_combo_round({round})"),
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum TxError {
    /// The program or runtime refused it (preflight or on chain). Final: not retried.
    #[error("{tx} rejected (signature {sig}): {detail}")]
    Rejected {
        tx: String,
        sig: String,
        detail: String,
    },
    /// Not confirmed after every attempt.
    #[error("{tx} not confirmed after {attempts} attempts (last signature {sig}): {detail}")]
    NotLanded {
        tx: String,
        attempts: u32,
        sig: String,
        detail: String,
    },
    /// Could not be built or signed (e.g. no admin keypair).
    #[error("{tx}: {detail}")]
    Setup { tx: String, detail: String },
}

/// Result of one send attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    Confirmed(String),
    Rejected { sig: String, detail: String },
    NotLanded { sig: String, detail: String },
}

/// Runs `f` (one attempt, numbered from 1) up to [`MAX_SEND_ATTEMPTS`] times.
/// A rejection is final. Each retry is logged at WARN.
///
/// A retry is a new transaction (new blockhash). Every keeper call fails
/// harmlessly when run twice (`StepNotAfterLast` for `post_step` and
/// `post_feed`, an existing Round or ComboRound account, `WrongRoundStatus`),
/// so a first attempt that lands late cannot apply twice.
pub fn send_with_retry(label: &str, mut f: impl FnMut(u32) -> Attempt) -> Result<String, TxError> {
    let mut last = (String::new(), String::new());
    for attempt in 1..=MAX_SEND_ATTEMPTS {
        match f(attempt) {
            Attempt::Confirmed(sig) => return Ok(sig),
            Attempt::Rejected { sig, detail } => {
                return Err(TxError::Rejected {
                    tx: label.to_string(),
                    sig,
                    detail,
                })
            }
            Attempt::NotLanded { sig, detail } => {
                if attempt < MAX_SEND_ATTEMPTS {
                    tracing::warn!(
                        "{label}: attempt {attempt}/{MAX_SEND_ATTEMPTS} not confirmed \
                         (signature {sig}): {detail}; retrying with a new blockhash"
                    );
                }
                last = (sig, detail);
            }
        }
    }
    Err(TxError::NotLanded {
        tx: label.to_string(),
        attempts: MAX_SEND_ATTEMPTS,
        sig: last.0,
        detail: last.1,
    })
}

/// The program as the keeper sees it.
pub trait Chain {
    /// Cluster clock (`Clock::unix_timestamp`), the program's `now`.
    fn now(&self) -> Result<i64, KeeperError>;
    fn keeper_key(&self) -> Pubkey;
    /// `None` when no admin keypair was given.
    fn admin_key(&self) -> Option<Pubkey>;
    fn config(&self) -> Result<Option<Config>, KeeperError>;
    fn index(&self, id: u64) -> Result<Option<IndexAccount>, KeeperError>;
    /// Every Round account of the index, with its address.
    fn rounds(&self, index_id: u64) -> Result<Vec<(Pubkey, Round)>, KeeperError>;
    /// Every Position account, with its address.
    fn positions(&self) -> Result<Vec<(Pubkey, Position)>, KeeperError>;
    /// The combo Feed account; `None` before `init_feed`.
    fn feed(&self) -> Result<Option<Box<Feed>>, KeeperError>;
    /// Every ComboRound account (preset and user-made), with its address.
    fn combo_rounds(&self) -> Result<Vec<(Pubkey, ComboRound)>, KeeperError>;
    /// Every ComboPosition account, with its address.
    fn combo_positions(&self) -> Result<Vec<(Pubkey, ComboPosition)>, KeeperError>;
    /// Sends and confirms; returns the signature.
    fn send(&self, tx: &Tx) -> Result<String, TxError>;
}

impl<C: Chain + ?Sized> Chain for std::sync::Arc<C> {
    fn now(&self) -> Result<i64, KeeperError> {
        (**self).now()
    }
    fn keeper_key(&self) -> Pubkey {
        (**self).keeper_key()
    }
    fn admin_key(&self) -> Option<Pubkey> {
        (**self).admin_key()
    }
    fn config(&self) -> Result<Option<Config>, KeeperError> {
        (**self).config()
    }
    fn index(&self, id: u64) -> Result<Option<IndexAccount>, KeeperError> {
        (**self).index(id)
    }
    fn rounds(&self, index_id: u64) -> Result<Vec<(Pubkey, Round)>, KeeperError> {
        (**self).rounds(index_id)
    }
    fn positions(&self) -> Result<Vec<(Pubkey, Position)>, KeeperError> {
        (**self).positions()
    }
    fn feed(&self) -> Result<Option<Box<Feed>>, KeeperError> {
        (**self).feed()
    }
    fn combo_rounds(&self) -> Result<Vec<(Pubkey, ComboRound)>, KeeperError> {
        (**self).combo_rounds()
    }
    fn combo_positions(&self) -> Result<Vec<(Pubkey, ComboPosition)>, KeeperError> {
        (**self).combo_positions()
    }
    fn send(&self, tx: &Tx) -> Result<String, TxError> {
        (**self).send(tx)
    }
}

/// Devnet over JSON-RPC. Calls block, so each runs in `block_in_place`
/// (the keeper runs on the multi-threaded runtime).
pub struct RpcChain {
    rpc: RpcClient,
    keeper: Keypair,
    admin: Option<Keypair>,
}

fn chain_err(what: &str) -> impl FnOnce(shadow_client::ClientError) -> KeeperError + '_ {
    move |e| KeeperError::Chain(format!("{what}: {e}"))
}

fn path_str(p: &Path) -> Result<&str, KeeperError> {
    p.to_str()
        .ok_or_else(|| KeeperError::Config(format!("keypair path {} is not UTF-8", p.display())))
}

impl RpcChain {
    pub fn new(url: &str, keeper: &Path, admin: Option<&Path>) -> Result<Self, KeeperError> {
        let keeper = srpc::load_keypair(path_str(keeper)?)
            .map_err(|e| KeeperError::Config(format!("KEEPER_KEYPAIR: {e}")))?;
        let admin = admin
            .map(|p| {
                srpc::load_keypair(path_str(p)?)
                    .map_err(|e| KeeperError::Config(format!("KEEPER_ADMIN_KEYPAIR: {e}")))
            })
            .transpose()?;
        Ok(Self {
            rpc: srpc::client(url),
            keeper,
            admin,
        })
    }

    fn instruction(&self, tx: &Tx) -> Result<(Instruction, &Keypair), TxError> {
        let keeper = self.keeper.pubkey();
        let index = |id: u64| shadow_client::index_pda(id).0;
        let round = |id: u64, start: i64| shadow_client::round_pda(&index(id), start).0;
        Ok(match tx {
            Tx::CreateIndex { id, members } => {
                let admin = self.admin.as_ref().ok_or_else(|| TxError::Setup {
                    tx: tx.label(),
                    detail: "create_index needs the admin keypair (KEEPER_ADMIN_KEYPAIR)".into(),
                })?;
                (
                    shadow_client::create_index(&admin.pubkey(), *id, members.clone()),
                    admin,
                )
            }
            Tx::PostStep {
                index_id,
                step_ts,
                weights,
                prices,
                publish_times,
            } => (
                shadow_client::post_step(
                    &keeper,
                    &index(*index_id),
                    *step_ts,
                    *weights,
                    *prices,
                    *publish_times,
                ),
                &self.keeper,
            ),
            Tx::OpenRound {
                index_id,
                start_ts,
                duration_secs,
            } => (
                shadow_client::open_round(&keeper, &index(*index_id), *start_ts, *duration_secs),
                &self.keeper,
            ),
            Tx::StartRound { index_id, start_ts } => (
                shadow_client::start_round(&index(*index_id), &round(*index_id, *start_ts)),
                &self.keeper,
            ),
            Tx::SettleRound { index_id, start_ts } => (
                shadow_client::settle_round(&index(*index_id), &round(*index_id, *start_ts)),
                &self.keeper,
            ),
            Tx::ExpireRound { index_id, start_ts } => (
                shadow_client::expire_round(&index(*index_id), &round(*index_id, *start_ts)),
                &self.keeper,
            ),
            Tx::PostFeed {
                step_ts,
                prices,
                publish_times,
                weights,
            } => (
                shadow_client::post_feed(&keeper, *step_ts, *prices, *publish_times, **weights),
                &self.keeper,
            ),
            Tx::OpenComboRound {
                members,
                start_ts,
                duration_secs,
            } => (
                shadow_client::open_combo_round(&keeper, members.clone(), *start_ts, *duration_secs),
                &self.keeper,
            ),
            Tx::StartComboRound { round } => {
                (shadow_client::start_combo_round(round), &self.keeper)
            }
            Tx::SettleComboRound { round } => {
                (shadow_client::settle_combo_round(round), &self.keeper)
            }
            Tx::ExpireComboRound { round } => {
                (shadow_client::expire_combo_round(round), &self.keeper)
            }
        })
    }

    fn attempt(&self, ix: &Instruction, payer: &Keypair) -> Attempt {
        let blockhash = match self.rpc.get_latest_blockhash() {
            Ok(b) => b,
            Err(e) => {
                return Attempt::NotLanded {
                    sig: "(not signed)".into(),
                    detail: format!("getLatestBlockhash: {e}"),
                }
            }
        };
        let tx = Transaction::new_signed_with_payer(
            std::slice::from_ref(ix),
            Some(&payer.pubkey()),
            &[payer],
            blockhash,
        );
        let sig = tx
            .signatures
            .first()
            .map(|s| s.to_string())
            .unwrap_or_default();
        match self.rpc.send_and_confirm_transaction(&tx) {
            Ok(s) => Attempt::Confirmed(s.to_string()),
            Err(e) => {
                if let Some(te) = e.get_transaction_error() {
                    return Attempt::Rejected {
                        sig,
                        detail: format!("{te}{}", program_log(&e)),
                    };
                }
                // Transport or confirmation error: ask for the status before
                // deciding the transaction did not land.
                let Some(s) = tx.signatures.first() else {
                    return Attempt::NotLanded {
                        sig,
                        detail: e.to_string(),
                    };
                };
                match self.rpc.get_signature_status(s) {
                    Ok(Some(Ok(()))) => {
                        tracing::warn!("signature {sig} confirmed after a send error: {e}");
                        Attempt::Confirmed(sig)
                    }
                    Ok(Some(Err(te))) => Attempt::Rejected {
                        sig,
                        detail: te.to_string(),
                    },
                    Ok(None) => Attempt::NotLanded {
                        sig,
                        detail: e.to_string(),
                    },
                    Err(se) => Attempt::NotLanded {
                        sig,
                        detail: format!("{e}; status check also failed: {se}"),
                    },
                }
            }
        }
    }
}

/// The program's own error line from preflight logs (Anchor prints
/// "AnchorError ... Error Code: X. Error Number: N. Error Message: M.").
fn program_log(e: &ClientError) -> String {
    let ErrorKind::RpcError(RpcError::RpcResponseError {
        data: RpcResponseErrorData::SendTransactionPreflightFailure(sim),
        ..
    }) = e.kind()
    else {
        return String::new();
    };
    let lines: Vec<&str> = sim
        .logs
        .iter()
        .flatten()
        .filter(|l| l.contains("Error") || l.contains("failed"))
        .map(String::as_str)
        .collect();
    if lines.is_empty() {
        String::new()
    } else {
        format!(" [preflight, not on chain] {}", lines.join(" | "))
    }
}

fn decode_all<T>(
    raw: Vec<(Pubkey, Vec<u8>)>,
    kind: &str,
    decode: impl Fn(&[u8]) -> shadow_client::Result<T>,
) -> Result<Vec<(Pubkey, T)>, KeeperError> {
    raw.into_iter()
        .map(|(k, d)| {
            decode(&d)
                .map(|v| (k, v))
                .map_err(|e| KeeperError::Chain(format!("{kind} {k}: {e}")))
        })
        .collect()
}

impl Chain for RpcChain {
    fn now(&self) -> Result<i64, KeeperError> {
        tokio::task::block_in_place(|| {
            let data = srpc::account_data(&self.rpc, &CLOCK_SYSVAR)
                .map_err(chain_err("read Clock sysvar"))?
                .ok_or_else(|| KeeperError::Chain("Clock sysvar missing".into()))?;
            let b: [u8; 8] = data
                .get(32..40)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| {
                    KeeperError::Chain(format!("Clock sysvar is {} bytes", data.len()))
                })?;
            Ok(i64::from_le_bytes(b))
        })
    }

    fn keeper_key(&self) -> Pubkey {
        self.keeper.pubkey()
    }

    fn admin_key(&self) -> Option<Pubkey> {
        self.admin.as_ref().map(|k| k.pubkey())
    }

    fn config(&self) -> Result<Option<Config>, KeeperError> {
        tokio::task::block_in_place(|| {
            srpc::account_data(&self.rpc, &shadow_client::config_pda().0)
                .map_err(chain_err("read Config"))?
                .map(|d| shadow_client::decode_config(&d).map_err(chain_err("decode Config")))
                .transpose()
        })
    }

    fn index(&self, id: u64) -> Result<Option<IndexAccount>, KeeperError> {
        tokio::task::block_in_place(|| {
            srpc::account_data(&self.rpc, &shadow_client::index_pda(id).0)
                .map_err(chain_err("read Index"))?
                .map(|d| shadow_client::decode_index(&d).map_err(chain_err("decode Index")))
                .transpose()
        })
    }

    fn rounds(&self, index_id: u64) -> Result<Vec<(Pubkey, Round)>, KeeperError> {
        let index = shadow_client::index_pda(index_id).0;
        let all = tokio::task::block_in_place(|| {
            srpc::program_accounts(&self.rpc, AccountKind::Round)
                .map_err(chain_err("getProgramAccounts Round"))
        })?;
        let all = decode_all(all, "Round", shadow_client::decode_round)?;
        Ok(all.into_iter().filter(|(_, r)| r.index == index).collect())
    }

    fn positions(&self) -> Result<Vec<(Pubkey, Position)>, KeeperError> {
        let all = tokio::task::block_in_place(|| {
            srpc::program_accounts(&self.rpc, AccountKind::Position)
                .map_err(chain_err("getProgramAccounts Position"))
        })?;
        decode_all(all, "Position", shadow_client::decode_position)
    }

    fn feed(&self) -> Result<Option<Box<Feed>>, KeeperError> {
        tokio::task::block_in_place(|| {
            srpc::account_data(&self.rpc, &shadow_client::feed_pda().0)
                .map_err(chain_err("read Feed"))?
                .map(|d| shadow_client::decode_feed(&d).map_err(chain_err("decode Feed")))
                .transpose()
        })
    }

    fn combo_rounds(&self) -> Result<Vec<(Pubkey, ComboRound)>, KeeperError> {
        let all = tokio::task::block_in_place(|| {
            srpc::program_accounts(&self.rpc, AccountKind::ComboRound)
                .map_err(chain_err("getProgramAccounts ComboRound"))
        })?;
        decode_all(all, "ComboRound", shadow_client::decode_combo_round)
    }

    fn combo_positions(&self) -> Result<Vec<(Pubkey, ComboPosition)>, KeeperError> {
        let all = tokio::task::block_in_place(|| {
            srpc::program_accounts(&self.rpc, AccountKind::ComboPosition)
                .map_err(chain_err("getProgramAccounts ComboPosition"))
        })?;
        decode_all(all, "ComboPosition", shadow_client::decode_combo_position)
    }

    fn send(&self, tx: &Tx) -> Result<String, TxError> {
        let (ix, payer) = self.instruction(tx)?;
        let label = tx.label();
        tokio::task::block_in_place(|| send_with_retry(&label, |_| self.attempt(&ix, payer)))
    }
}
