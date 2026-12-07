//! Keeper errors. Every error carries enough context to act on; none is
//! swallowed or turned into a default value.

use solana_pubkey::Pubkey;

#[derive(Debug, thiserror::Error)]
pub enum KeeperError {
    #[error("config: {0}")]
    Config(String),

    /// Reading devnet state failed (RPC or decode).
    #[error("devnet: {0}")]
    Chain(String),

    /// A transaction was not confirmed. Carries the signature when one exists.
    #[error(transparent)]
    Tx(#[from] crate::chain::TxError),

    #[error("price source {source_name}: {err}")]
    Price {
        source_name: &'static str,
        #[source]
        err: price_feed::PriceError,
    },

    /// A quote is older than the program's `MAX_PRICE_AGE_SECS`. The program
    /// would reject the step (`PriceTooOld`), so the keeper does not use it.
    #[error(
        "{asset} price from {source_name} published at {publish_time} is {age}s before {ref_ts} \
         (max {max_age}s): refusing a stale price"
    )]
    StalePrice {
        asset: &'static str,
        source_name: &'static str,
        publish_time: i64,
        ref_ts: i64,
        age: i64,
        max_age: i64,
    },

    #[error("phoenix snapshot: {0}")]
    Phoenix(#[from] phoenix_reader::ReaderError),

    /// A program rule (`shadow::rules`) rejected the step. `detail` is the
    /// program error, the same one the chain would return.
    #[error("index {index}: program rule {op} failed: {detail}")]
    Program {
        index: &'static str,
        op: &'static str,
        detail: String,
    },

    #[error("index {index}: {op}: {err}")]
    Math {
        index: &'static str,
        op: &'static str,
        err: index_math::MathError,
    },

    #[error("index {index}: member {trader} has no usable weights: {detail}")]
    Member {
        index: &'static str,
        trader: Pubkey,
        detail: String,
    },

    #[error("trader {trader}: {detail}")]
    Trader { trader: Pubkey, detail: String },

    #[error("db: {context}: {err}")]
    Db {
        context: String,
        #[source]
        err: rusqlite::Error,
    },

    #[error("db contents: {0}")]
    DbContents(String),

    #[error("clock: {0}")]
    Clock(String),

    #[error("background task: {0}")]
    Task(String),

    #[error("keeper state: {0}")]
    State(String),
}

impl KeeperError {
    pub(crate) fn db(context: impl Into<String>) -> impl FnOnce(rusqlite::Error) -> Self {
        let context = context.into();
        move |err| KeeperError::Db { context, err }
    }
}
