//! Disclosed house liquidity bot for Shadow.
//!
//! - `decide`: pure deposit and claim rules for index and combo rounds (unit-tested).
//! - `config`: environment parsing (unit-tested).
//! - `retry`: bounded retry with logs (unit-tested).
//! - `chain`: the `Chain` trait and its RPC implementation (devnet).
//! - `bot`: the poll loop over any `Chain` (unit-tested on a fake chain).

pub mod bot;
pub mod chain;
pub mod config;
pub mod decide;
pub mod retry;
