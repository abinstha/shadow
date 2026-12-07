//! The step loop: wait for a step boundary, fetch prices and the Phoenix
//! snapshot, plan the step, write it, commit it, log one line.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use index_math::{ASSETS, INDEX_ONE, STEP_SECS};
use phoenix_reader::TraderSnapshot;
use price_feed::PriceSource;
use solana_pubkey::Pubkey;

use crate::engine::{Engine, RoundStatus, StepInputs, StepReport, ASSET_NAMES};
use crate::error::KeeperError;
use crate::store::Store;

/// A quote older than this at log time is flagged `STALE` in the step line.
/// The step itself rejects any quote older than the program's
/// `MAX_PRICE_AGE_SECS` before `step_ts` (`engine::check_fresh`), so this flag
/// only shows a step that was written late.
pub const STALE_AFTER_SECS: i64 = 300;

/// Source of active Phoenix traders.
pub trait TraderSource {
    fn fetch(&self) -> impl Future<Output = Result<Vec<TraderSnapshot>, KeeperError>> + Send;

    /// Owner wallet of each trader account (combo universe rows).
    /// A source without owners returns an error, never an empty map.
    fn authorities(
        &self,
        traders: Vec<Pubkey>,
    ) -> impl Future<Output = Result<HashMap<Pubkey, Pubkey>, KeeperError>> + Send {
        async move {
            Err(KeeperError::State(format!(
                "this trader source has no owners ({} traders asked)",
                traders.len()
            )))
        }
    }
}

/// Phoenix mainnet through `phoenix-reader` (blocking HTTP, run off the async threads).
#[derive(Debug, Clone)]
pub struct PhoenixSource {
    pub rpc_url: String,
}

impl TraderSource for PhoenixSource {
    async fn fetch(&self) -> Result<Vec<TraderSnapshot>, KeeperError> {
        let url = self.rpc_url.clone();
        tokio::task::spawn_blocking(move || phoenix_reader::fetch_snapshot(&url))
            .await
            .map_err(|e| KeeperError::Task(format!("phoenix fetch task: {e}")))?
            .map_err(KeeperError::from)
    }

    /// Reads the trader accounts on mainnet (getMultipleAccounts) and takes the
    /// verified authority from each header. A missing account is an error.
    async fn authorities(&self, traders: Vec<Pubkey>) -> Result<HashMap<Pubkey, Pubkey>, KeeperError> {
        let url = self.rpc_url.clone();
        tokio::task::spawn_blocking(move || {
            let rpc = phoenix_reader::RpcClient::new(&url)?;
            let mut out = HashMap::with_capacity(traders.len());
            for chunk in traders.chunks(phoenix_reader::rpc::MAX_ACCOUNTS_PER_CALL) {
                let batch = rpc.get_multiple_accounts(chunk, None)?;
                for (t, account) in chunk.iter().zip(batch.accounts) {
                    let account = account
                        .ok_or(phoenix_reader::ReaderError::MissingAccount { address: *t })?;
                    if account.owner != phoenix_reader::PHOENIX_PROGRAM_ID {
                        return Err(phoenix_reader::ReaderError::WrongOwner {
                            address: *t,
                            owner: account.owner,
                            expected: phoenix_reader::PHOENIX_PROGRAM_ID,
                        });
                    }
                    let owner = phoenix_reader::authority_from_trader_account(
                        t,
                        &account.data,
                        &phoenix_reader::PHOENIX_PROGRAM_ID,
                    )?;
                    out.insert(*t, owner);
                }
            }
            Ok::<_, phoenix_reader::ReaderError>(out)
        })
        .await
        .map_err(|e| KeeperError::Task(format!("authority fetch task: {e}")))?
        .map_err(KeeperError::from)
    }
}

/// Wall clock, abstracted so tests can run many steps without waiting.
pub trait Clock {
    fn now(&self) -> Result<i64, KeeperError>;
    fn sleep_until(&self, ts: i64) -> impl Future<Output = ()> + Send;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Result<i64, KeeperError> {
        let d = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| KeeperError::Clock(format!("system time before 1970: {e}")))?;
        i64::try_from(d.as_secs()).map_err(|e| KeeperError::Clock(format!("unix seconds: {e}")))
    }

    async fn sleep_until(&self, ts: i64) {
        // A target in the past (or before 1970) means no wait.
        let target = u64::try_from(ts).map(|s| UNIX_EPOCH + Duration::from_secs(s));
        if let Ok(target) = target {
            if let Ok(wait) = target.duration_since(SystemTime::now()) {
                tokio::time::sleep(wait).await;
            }
        }
    }
}

/// First step boundary strictly after `now`.
pub fn next_boundary(now: i64) -> Result<i64, KeeperError> {
    now.checked_div(STEP_SECS)
        .and_then(|q| q.checked_add(1))
        .and_then(|q| q.checked_mul(STEP_SECS))
        .ok_or_else(|| KeeperError::Clock(format!("next step boundary after {now} overflows")))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunSummary {
    pub ok: u64,
    pub failed: u64,
}

pub struct Keeper<P, T, C> {
    pub prices: P,
    pub traders: T,
    pub clock: C,
    pub engine: Engine,
    pub store: Store,
}

impl<P: PriceSource, T: TraderSource, C: Clock> Keeper<P, T, C> {
    /// One step at `step_ts`. On error nothing is written and the state is unchanged,
    /// so the next step is a gap for the program (rho = 0).
    pub async fn step(&mut self, step_ts: i64) -> Result<StepReport, KeeperError> {
        let (quotes, traders) = tokio::join!(self.prices.latest(), self.traders.fetch());
        let quotes = quotes.map_err(|err| KeeperError::Price {
            source_name: self.prices.name(),
            err,
        })?;
        let traders = traders?;
        let now = self.clock.now()?;
        let (next, report) = self.engine.plan(&StepInputs {
            step_ts,
            now,
            quotes,
            traders: &traders,
        })?;
        self.store.write_step(&report)?;
        self.engine.commit(next);
        Ok(report)
    }

    /// Step on every boundary. Stops after `max_steps` attempts when given.
    /// A failed step is logged with its error and the loop goes on.
    pub async fn run(&mut self, max_steps: Option<u64>) -> Result<RunSummary, KeeperError> {
        let mut sum = RunSummary::default();
        loop {
            if max_steps.is_some_and(|m| sum.ok + sum.failed >= m) {
                return Ok(sum);
            }
            let t = next_boundary(self.clock.now()?)?;
            self.clock.sleep_until(t).await;
            match self.step(t).await {
                Ok(report) => {
                    sum.ok += 1;
                    tracing::info!("{}", format_step(&report));
                    for (trader, why) in &report.skipped {
                        tracing::warn!("step ts={t} trader {trader} left out: {why}");
                    }
                }
                Err(e) => {
                    sum.failed += 1;
                    tracing::error!(
                        "step ts={t} FAILED (nothing written; next step is a gap): {e}"
                    );
                }
            }
        }
    }
}

/// Fixed-point decimal: `v / 10^decimals`.
pub fn fixed(v: i128, decimals: u32) -> String {
    let scale = 10i128.pow(decimals);
    let sign = if v < 0 { "-" } else { "" };
    let a = v.unsigned_abs();
    let s = scale.unsigned_abs();
    format!(
        "{sign}{}.{:0width$}",
        a / s,
        a % s,
        width = decimals as usize
    )
}

/// The one log line per step.
pub fn format_step(r: &StepReport) -> String {
    let mut s = format!("step ts={} src={}", r.step_ts, r.quotes[0].source);
    for (a, q) in ASSET_NAMES.iter().zip(r.quotes.iter()) {
        let age = r.now.saturating_sub(q.publish_time);
        let stale = if age > STALE_AFTER_SECS { " STALE" } else { "" };
        let _ = write!(
            s,
            " {a}={}(age {age}s{stale})",
            fixed(i128::from(q.price_1e8), 8)
        );
    }
    let _ = write!(s, " traders={} skipped={}", r.trader_count, r.skipped.len());
    for ix in &r.indexes {
        let o = &ix.outcome;
        // rho is at 1e9; 7 decimals of it is the percentage.
        let rho: [String; ASSETS] = o.rho.map(|x| fixed(i128::from(x), 7));
        let (opened, started, settled) =
            ix.round_changes
                .iter()
                .fold((0, 0, 0), |(a, b, c), rc| match rc.status {
                    RoundStatus::Open => (a + 1, b, c),
                    RoundStatus::Live => (a, b + 1, c),
                    RoundStatus::Settled => (a, b, c + 1),
                });
        let _ = write!(
            s,
            " | {} members={}{} missing={} obs={:?} lagged={:?} limit={} applied={:?} rho%=[{}] value={}{} live={} rounds(+{opened} start {started} settle {settled})",
            ix.id,
            ix.members.len(),
            if ix.members_changed { "(new)" } else { "" },
            ix.missing_members,
            ix.observed,
            o.lagged,
            o.limit_bps,
            o.applied,
            rho.join(","),
            fixed(i128::from(o.value), INDEX_ONE.ilog10()),
            if o.contiguous { "" } else { " gap" },
            ix.live_rounds,
        );
    }
    s
}
