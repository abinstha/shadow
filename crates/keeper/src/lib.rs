//! Shadow keeper.
//!
//! Every 60 s on a step boundary it reads prices (`price-feed`, chosen by
//! `PRICE_SOURCE`) and the Phoenix mainnet snapshot (`phoenix-reader`),
//! computes member and basket weights for each group index, advances each
//! index with the program's own `post_step` rule, and writes the API tables.

pub mod chain;
pub mod combo;
pub mod config;
pub mod engine;
pub mod error;
pub mod runner;
pub mod store;
pub mod submit;

pub use config::{Command, Config, Mode};
pub use engine::{Engine, IndexDef, IndexState, RoundTiming, StepInputs, StepReport, INDEXES};
pub use error::KeeperError;
pub use runner::{
    format_step, Clock, Keeper, PhoenixSource, RunSummary, SystemClock, TraderSource,
};
pub use store::Store;

/// Load or create the state of every index in [`INDEXES`] from the store (dry-run).
pub fn load_engine(store: &Store, timing: RoundTiming) -> Result<Engine, KeeperError> {
    store.check_ownership(&INDEXES)?;
    let mut states = Vec::with_capacity(INDEXES.len());
    for (i, def) in INDEXES.iter().enumerate() {
        let id = u64::try_from(i).map_err(|_| KeeperError::State(format!("index number {i}")))?;
        states.push(store.load_index(*def, id)?);
    }
    Ok(Engine::new(states, timing))
}
