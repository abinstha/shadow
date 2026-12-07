//! `--submit`: drive the Shadow program on devnet and mirror it into SQLite.
//!
//! Two flows share one step (one price and Phoenix read):
//!
//! - **Combos (Round 3, always on):** `post_feed` with every universe trader's
//!   weights, then start, settle and expire every ComboRound (preset or
//!   user-made), open the preset rounds ahead, and mirror the universe, combo
//!   rounds, positions and an off-chain replay (charts) into SQLite.
//! - **Index 1 (legacy, `KEEPER_LEGACY_INDEX=1`):** create the demo index
//!   ("Top 10 Phoenix traders") if missing, `post_step` the members' basket
//!   weights, start/settle/expire/open its rounds and mirror them.
//! - **Truth:** the chain. The keeper runs the program's own rules
//!   (`shadow::rules::post_step`, `shadow::combo::post_feed`) on copies of the
//!   accounts only as pre-checks and for the log line.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::future::Future;

use index_math::{basket_weights, matched_amount, Weights, ASSETS, INDEX_ONE};
use phoenix_reader::{rank_top_by_net_exposure, ExposureFilter, TraderSnapshot};
use price_feed::{PriceSource, Quote};
use shadow::constants::EXPIRE_AFTER_SECS;
use shadow::rules::{self, StepInput, StepOutcome};
use shadow::combo::FeedInput;
use shadow::state::{IndexAccount, Position, Round, RoundStatus, Side};
use solana_pubkey::Pubkey;

use crate::chain::{Chain, Tx};
use crate::combo::{
    combo_mirror, observe_feed, plan_combo_ops, plan_preset_opens, universe_rows, ComboOp,
    ComboTiming, FeedObs, OpenPlan,
};
use crate::engine::{check_fresh, trader_row, RoundTiming, TraderRow, ASSET_NAMES, MEMBERS};
use crate::error::KeeperError;
use crate::runner::{fixed, next_boundary, Clock, RunSummary, TraderSource};
use crate::store::Store;

/// The on-chain index this keeper drives and its API row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemoIndex {
    /// Index PDA seed (`create_index` id).
    pub chain_id: u64,
    /// `indexes.id` in the API DB.
    pub slug: &'static str,
    pub name: &'static str,
}

/// The one demo index: "Top 10 Phoenix traders" by net directional exposure.
pub const DEMO_INDEX: DemoIndex = DemoIndex {
    chain_id: 1,
    slug: "top10-phoenix",
    name: "Top 10 Phoenix traders",
};

/// A round start closer than this to the cluster clock is not opened: the
/// transaction could land after `start_ts` (`StartNotInFuture`), and nobody
/// could deposit anyway.
pub const OPEN_MARGIN_SECS: i64 = 15;

/// Combo round calls and preset opens are sent only until this many seconds
/// after the step boundary. Each call waits for its confirmation, and anyone
/// can open rounds for free, so an unbounded list would delay the next
/// `post_feed` (gap steps for every Live round, or a passed ring). Calls not
/// sent are planned again from chain state at the next step.
pub const COMBO_OPS_BUDGET_SECS: i64 = 40;

/// Seconds the keeper waits (1 s each, logged) for the cluster clock to reach
/// `step_ts`. `post_step` rejects a step in the cluster's future.
pub const CLOCK_WAIT_TRIES: u32 = 10;

/// A round call the keeper makes after `post_step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundOp {
    Settle { start_ts: i64 },
    Start { start_ts: i64 },
    Expire { start_ts: i64 },
    Open { start_ts: i64, duration_secs: u32 },
}

impl RoundOp {
    pub fn tx(self, index_id: u64) -> Tx {
        match self {
            RoundOp::Settle { start_ts } => Tx::SettleRound { index_id, start_ts },
            RoundOp::Start { start_ts } => Tx::StartRound { index_id, start_ts },
            RoundOp::Expire { start_ts } => Tx::ExpireRound { index_id, start_ts },
            RoundOp::Open {
                start_ts,
                duration_secs,
            } => Tx::OpenRound {
                index_id,
                start_ts,
                duration_secs,
            },
        }
    }
}

/// Round calls due at cluster time `now`, in send order: settles, starts,
/// expiries (each frees a slot), then opens.
///
/// - **Start:** an Open round at or after `start_ts` whose start value is
///   captured, or with an empty side (`start_round` makes it refund-only).
/// - **Settle:** a Live round whose end value is captured.
/// - **Expire:** a value still missing `EXPIRE_AFTER_SECS` after it was due.
/// - **Open:** the next two round starts after `max(now, last_step_ts)`, so
///   the next round is open at least one full period before it starts. A start
///   within `OPEN_MARGIN_SECS` of `now` is skipped.
pub fn plan_round_ops(
    index: &IndexAccount,
    rounds: &[Round],
    now: i64,
    timing: RoundTiming,
) -> Result<Vec<RoundOp>, KeeperError> {
    let mut settle = Vec::new();
    let mut start = Vec::new();
    let mut expire = Vec::new();
    let mut sorted: Vec<&Round> = rounds.iter().collect();
    sorted.sort_by_key(|r| r.start_ts);
    for r in sorted {
        if r.status == RoundStatus::Settled {
            continue;
        }
        let slot = index
            .rounds
            .iter()
            .find(|s| s.used == 1 && s.start_ts == r.start_ts)
            .ok_or_else(|| {
                KeeperError::Chain(format!(
                    "round {} is {:?} but has no slot on index {}",
                    r.start_ts, r.status, index.id
                ))
            })?;
        let deadline = |ts: i64| {
            ts.checked_add(EXPIRE_AFTER_SECS)
                .ok_or_else(|| KeeperError::State(format!("expiry of {ts} overflows")))
        };
        match r.status {
            RoundStatus::Open if now >= r.start_ts => {
                let empty_side = r.back_total.min(r.fade_total) == 0;
                if slot.has_start == 1 || empty_side {
                    start.push(RoundOp::Start {
                        start_ts: r.start_ts,
                    });
                } else if now >= deadline(r.start_ts)? {
                    expire.push(RoundOp::Expire {
                        start_ts: r.start_ts,
                    });
                }
            }
            RoundStatus::Live => {
                if slot.has_end == 1 {
                    settle.push(RoundOp::Settle {
                        start_ts: r.start_ts,
                    });
                } else if now >= deadline(r.end_ts)? {
                    expire.push(RoundOp::Expire {
                        start_ts: r.start_ts,
                    });
                }
            }
            _ => {}
        }
    }
    let mut ops = settle;
    ops.extend(start);
    ops.extend(expire);
    let first = timing.next_start_after(now.max(index.last_step_ts))?;
    for start_ts in [first, first.saturating_add(timing.every_secs)] {
        let exists = rounds.iter().any(|r| r.start_ts == start_ts);
        if !exists && start_ts - now >= OPEN_MARGIN_SECS {
            ops.push(RoundOp::Open {
                start_ts,
                duration_secs: timing.round_secs,
            });
        }
    }
    Ok(ops)
}

// ---------------------------------------------------------------- index creation

/// Fills `TraderSnapshot::authority` for the ranking candidates.
pub trait AuthoritySource {
    fn fill(
        &self,
        traders: Vec<TraderSnapshot>,
        prices_1e8: [u64; ASSETS],
    ) -> impl Future<Output = Result<Vec<TraderSnapshot>, KeeperError>> + Send;
}

/// Owners from the Phoenix trader accounts on mainnet (one getMultipleAccounts).
#[derive(Debug, Clone)]
pub struct PhoenixAuthorities {
    pub rpc_url: String,
}

impl AuthoritySource for PhoenixAuthorities {
    async fn fill(
        &self,
        mut traders: Vec<TraderSnapshot>,
        prices_1e8: [u64; ASSETS],
    ) -> Result<Vec<TraderSnapshot>, KeeperError> {
        let url = self.rpc_url.clone();
        tokio::task::spawn_blocking(move || {
            let rpc = phoenix_reader::RpcClient::new(&url)?;
            phoenix_reader::fetch_candidate_authorities(
                &rpc,
                &mut traders,
                prices_1e8,
                ExposureFilter::DEMO,
            )?;
            Ok::<_, phoenix_reader::ReaderError>(traders)
        })
        .await
        .map_err(|e| KeeperError::Task(format!("authority fetch task: {e}")))?
        .map_err(KeeperError::from)
    }
}

/// One ranked member, for the creation log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedMember {
    pub trader: Pubkey,
    pub owner: Pubkey,
    /// USD at 1e6.
    pub equity: i64,
    pub weights: Weights,
    pub net_exposure_bps: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ensured {
    Exists,
    Created {
        signature: String,
        members: Vec<RankedMember>,
    },
}

/// Creates the index if its account does not exist. Members: the top
/// [`MEMBERS`] by net exposure (`ExposureFilter::DEMO`), one per owner.
/// Fewer than [`MEMBERS`] ranked traders is an error, not a smaller index.
pub async fn ensure_index<P, T, A, X>(
    prices: &P,
    traders: &T,
    auth: &A,
    chain: &X,
    def: DemoIndex,
) -> Result<Ensured, KeeperError>
where
    P: PriceSource,
    T: TraderSource,
    A: AuthoritySource,
    X: Chain,
{
    if chain.index(def.chain_id)?.is_some() {
        return Ok(Ensured::Exists);
    }
    let admin = chain.admin_key().ok_or_else(|| {
        KeeperError::Config(format!(
            "index {} does not exist on chain; creating it needs the admin keypair \
             (KEEPER_ADMIN_KEYPAIR)",
            def.chain_id
        ))
    })?;
    let config = chain.config()?.ok_or_else(|| {
        KeeperError::Chain("Config account missing: run shadow-admin init-config".into())
    })?;
    if config.admin != admin {
        return Err(KeeperError::Config(format!(
            "KEEPER_ADMIN_KEYPAIR is {admin}, but the program admin is {}",
            config.admin
        )));
    }
    let (quotes, snapshot) = tokio::join!(prices.latest(), traders.fetch());
    let quotes = quotes.map_err(|err| KeeperError::Price {
        source_name: prices.name(),
        err,
    })?;
    check_fresh(&quotes, chain.now()?)?;
    let p = quotes.map(|q| q.price_1e8);
    let filled = auth.fill(snapshot?, p).await?;
    let ranked = rank_top_by_net_exposure(&filled, p, ExposureFilter::DEMO, MEMBERS)?;
    if ranked.len() != MEMBERS {
        return Err(KeeperError::State(format!(
            "ranked {} traders, need {MEMBERS} (equity >= {} quote lots, net exposure >= {} bps, \
             one per owner)",
            ranked.len(),
            ExposureFilter::DEMO.min_equity_quote_lots,
            ExposureFilter::DEMO.min_net_exposure_bps
        )));
    }
    let members: Vec<RankedMember> = ranked
        .iter()
        .map(|m| RankedMember {
            trader: m.trader.trader,
            owner: m.authority,
            equity: m.trader.equity_quote_lots,
            weights: m.weights,
            net_exposure_bps: m.net_exposure_bps,
        })
        .collect();
    let signature = chain.send(&Tx::CreateIndex {
        id: def.chain_id,
        members: members.iter().map(|m| m.trader).collect(),
    })?;
    Ok(Ensured::Created { signature, members })
}

// ---------------------------------------------------------------- mirror

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundRow {
    pub start_ts: i64,
    pub end_ts: i64,
    pub status: &'static str,
    pub back_total: u64,
    pub fade_total: u64,
    pub matched_total: u64,
    /// `None` while open, and for a refund-only round that never captured one.
    pub start_value: Option<u64>,
    pub final_return: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionRow {
    pub address: Pubkey,
    pub owner: Pubkey,
    pub round_id: i64,
    pub side: &'static str,
    pub amount: u64,
    pub offset: u64,
    /// `None` until the round starts.
    pub matched: Option<u64>,
    pub claimed: bool,
    /// Matched payout plus refund (`rules::claim_amount`); `None` until settled.
    pub payout: Option<u64>,
}

/// What the API tables get from the chain for one index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainMirror {
    pub slug: &'static str,
    pub name: &'static str,
    pub value: u64,
    pub last_step_ts: i64,
    pub members: Vec<Pubkey>,
    /// The Index account's value ring, `(ts, value)`.
    pub history: Vec<(i64, u64)>,
    pub rounds: Vec<RoundRow>,
    pub positions: Vec<PositionRow>,
}

fn status_db(s: RoundStatus) -> &'static str {
    match s {
        RoundStatus::Open => "open",
        RoundStatus::Live => "live",
        RoundStatus::Settled => "settled",
    }
}

/// Rows for the API from the Index, its Round accounts and every Position
/// account (positions of other indexes' rounds are left out).
pub fn mirror(
    def: DemoIndex,
    index: &IndexAccount,
    rounds: &[(Pubkey, Round)],
    positions: &[(Pubkey, Position)],
) -> Result<ChainMirror, KeeperError> {
    let mut history: Vec<(i64, u64)> = index
        .value_ring
        .iter()
        .filter(|p| p.ts > 0)
        .map(|p| (p.ts, p.value))
        .collect();
    history.sort_unstable();
    let mut by_key: HashMap<Pubkey, &Round> = HashMap::new();
    let mut round_rows = Vec::with_capacity(rounds.len());
    for (k, r) in rounds {
        by_key.insert(*k, r);
        let open = r.status == RoundStatus::Open;
        round_rows.push(RoundRow {
            start_ts: r.start_ts,
            end_ts: r.end_ts,
            status: status_db(r.status),
            back_total: r.back_total,
            fade_total: r.fade_total,
            matched_total: r.matched_total,
            start_value: (!open && r.start_value > 0).then_some(r.start_value),
            final_return: (r.status == RoundStatus::Settled).then_some(r.final_return),
        });
    }
    round_rows.sort_by_key(|r| r.start_ts);
    let mut pos_rows = Vec::new();
    for (k, p) in positions {
        let Some(r) = by_key.get(&p.round) else {
            continue;
        };
        let matched = match r.status {
            RoundStatus::Open => None,
            _ if r.refund_only => Some(0),
            _ => Some(matched_amount(p.offset, p.amount, r.matched_total)),
        };
        let payout =
            if r.status == RoundStatus::Settled {
                Some(rules::claim_amount(r, p).map_err(|e| {
                    KeeperError::Chain(format!("position {k}: claim_amount: {e:?}"))
                })?)
            } else {
                None
            };
        pos_rows.push(PositionRow {
            address: *k,
            owner: p.owner,
            round_id: r.start_ts,
            side: match p.side {
                Side::Back => "back",
                Side::Fade => "fade",
            },
            amount: p.amount,
            offset: p.offset,
            matched,
            claimed: p.claimed,
            payout,
        });
    }
    pos_rows.sort_by_key(|p| (p.round_id, p.address.to_bytes()));
    Ok(ChainMirror {
        slug: def.slug,
        name: def.name,
        value: index.value,
        last_step_ts: index.last_step_ts,
        members: index.members().to_vec(),
        history,
        rounds: round_rows,
        positions: pos_rows,
    })
}

// ---------------------------------------------------------------- step loop

/// What one submit step did.
#[derive(Debug, Clone)]
pub struct SubmitStep {
    pub step_ts: i64,
    /// The Index-1 flow ran this step (`KEEPER_LEGACY_INDEX=1`).
    pub legacy: bool,
    /// Confirmed `post_step` signature, or why there is none.
    pub post_step: Result<String, String>,
    /// The local pre-check of `post_step` (what the program computes).
    pub outcome: Option<StepOutcome>,
    pub quotes: Option<[Quote; ASSETS]>,
    pub observed: Option<Weights>,
    pub trader_count: usize,
    pub missing_members: usize,
    /// Index value on chain after the step.
    pub chain_value: Option<u64>,
    pub ops: Vec<(RoundOp, Result<String, String>)>,
    /// Confirmed `post_feed` signature, or why there is none; `None` when the
    /// combo flow is off.
    pub post_feed: Option<Result<String, String>>,
    pub universe_len: usize,
    /// Universe traders not in the active set (posted with zero weights).
    pub feed_missing: usize,
    /// Combo calls (`label`, signature or error), in send order.
    pub combo_ops: Vec<(String, Result<String, String>)>,
    /// Combo calls and preset opens not sent because the step reached
    /// `COMBO_OPS_BUDGET_SECS` (planned again next step).
    pub combo_deferred: usize,
    /// Every failure of this step (each also logged at ERROR).
    pub failures: Vec<String>,
}

impl SubmitStep {
    fn new(step_ts: i64, legacy: bool, combos: bool) -> Self {
        let off = |what: &str| Err(format!("{what} flow off"));
        Self {
            step_ts,
            legacy,
            post_step: if legacy { Err("not sent".into()) } else { off("index") },
            outcome: None,
            quotes: None,
            observed: None,
            trader_count: 0,
            missing_members: 0,
            chain_value: None,
            ops: Vec::new(),
            post_feed: combos.then(|| Err("not sent".into())),
            universe_len: 0,
            feed_missing: 0,
            combo_ops: Vec::new(),
            combo_deferred: 0,
            failures: Vec::new(),
        }
    }

    /// True only with a confirmed `post_step` (legacy on), a confirmed
    /// `post_feed` (combos on), and no other failure.
    pub fn ok(&self) -> bool {
        (!self.legacy || self.post_step.is_ok())
            && self.post_feed.as_ref().is_none_or(|r| r.is_ok())
            && self.failures.is_empty()
    }

    fn fail(&mut self, msg: String) {
        tracing::error!("step ts={}: {msg}", self.step_ts);
        self.failures.push(msg);
    }
}

pub struct SubmitKeeper<P, T, C, X> {
    pub prices: P,
    pub traders: T,
    /// Wall clock: step boundaries.
    pub clock: C,
    /// The program (its clock is the program's `now`).
    pub chain: X,
    pub store: Store,
    /// Index-1 round length and spacing.
    pub timing: RoundTiming,
    /// The Index-1 flow; `None` = off (`KEEPER_LEGACY_INDEX` unset or 0).
    pub legacy: Option<DemoIndex>,
    /// The combo flow; `None` = off.
    pub combos: Option<ComboTiming>,
    /// Owners of the universe traders, read once per universe epoch.
    owners: Option<(u64, HashMap<Pubkey, Pubkey>)>,
}

/// Inputs of one `post_step` and the trader rows to write when it confirms.
struct Prepared {
    tx: Tx,
    outcome: StepOutcome,
    rows: Vec<TraderRow>,
}

/// Inputs of one `post_feed`.
struct PreparedFeed {
    tx: Tx,
    obs: FeedObs,
}

/// Waits (bounded, logged) until the cluster clock reaches `step_ts`.
/// Free functions borrow only what they use: the store is not `Sync`.
async fn wait_for_cluster<C: Clock, X: Chain>(
    chain: &X,
    clock: &C,
    step_ts: i64,
) -> Result<i64, KeeperError> {
    let mut now = chain.now()?;
    for i in 1..=CLOCK_WAIT_TRIES {
        if now >= step_ts {
            return Ok(now);
        }
        tracing::warn!(
            "step ts={step_ts}: cluster clock {now} is behind; waiting 1 s ({i}/{CLOCK_WAIT_TRIES})"
        );
        let wall = clock.now()?;
        clock.sleep_until(wall.saturating_add(1)).await;
        now = chain.now()?;
    }
    if now >= step_ts {
        return Ok(now);
    }
    Err(KeeperError::State(format!(
        "cluster clock {now} is still before step_ts {step_ts} after {CLOCK_WAIT_TRIES} s; \
         post_step would fail with StepInFuture"
    )))
}

/// Prices and the Phoenix snapshot for one step (one read for both flows).
async fn fetch_inputs<P: PriceSource, T: TraderSource>(
    prices_src: &P,
    traders_src: &T,
    s: &mut SubmitStep,
) -> Result<([Quote; ASSETS], Vec<TraderSnapshot>), KeeperError> {
    let (quotes, traders) = tokio::join!(prices_src.latest(), traders_src.fetch());
    let quotes = quotes.map_err(|err| KeeperError::Price {
        source_name: prices_src.name(),
        err,
    })?;
    s.quotes = Some(quotes);
    let traders = traders?;
    s.trader_count = traders.len();
    check_fresh(&quotes, s.step_ts)?;
    Ok((quotes, traders))
}

/// Computes the Index-1 basket and pre-checks it with the program rule.
fn prepare<X: Chain>(
    chain: &X,
    def: DemoIndex,
    s: &mut SubmitStep,
    cluster_now: i64,
    quotes: &[Quote; ASSETS],
    traders: &[TraderSnapshot],
) -> Result<Prepared, KeeperError> {
    let prices = quotes.map(|q| q.price_1e8);
    let publish_times = quotes.map(|q| q.publish_time);
    let index = chain
        .index(def.chain_id)?
        .ok_or_else(|| KeeperError::Chain(format!("index {} does not exist", def.chain_id)))?;

    let mut rows = Vec::with_capacity(traders.len());
    let mut weights: HashMap<Pubkey, Result<Weights, String>> = HashMap::new();
    for t in traders {
        match trader_row(t, prices) {
            Ok(row) => {
                weights.insert(t.trader, Ok(row.weights));
                rows.push(row);
            }
            Err(e) => {
                tracing::warn!("step ts={} trader {} left out: {e}", s.step_ts, t.trader);
                weights.insert(t.trader, Err(e.to_string()));
            }
        }
    }
    let mut member_w = Vec::with_capacity(MEMBERS);
    for m in index.members() {
        match weights.get(m) {
            // Left the active trader set: zero exposure (counted in the log).
            None => {
                s.missing_members += 1;
                member_w.push([0; ASSETS]);
            }
            Some(Ok(w)) => member_w.push(*w),
            Some(Err(detail)) => {
                return Err(KeeperError::Member {
                    index: def.slug,
                    trader: *m,
                    detail: detail.clone(),
                })
            }
        }
    }
    let observed = basket_weights(&member_w).map_err(|err| KeeperError::Math {
        index: def.slug,
        op: "basket_weights",
        err,
    })?;
    s.observed = Some(observed);
    let mut copy = index;
    let outcome = rules::post_step(
        &mut copy,
        &StepInput {
            step_ts: s.step_ts,
            observed_weights: observed,
            prices,
            publish_times,
        },
        cluster_now,
    )
    .map_err(|e| KeeperError::Program {
        index: def.slug,
        op: "post_step (pre-check, not sent)",
        detail: format!("{e:?} ({e})"),
    })?;
    Ok(Prepared {
        tx: Tx::PostStep {
            index_id: def.chain_id,
            step_ts: s.step_ts,
            weights: observed,
            prices,
            publish_times,
        },
        outcome,
        rows,
    })
}

fn feed_missing() -> KeeperError {
    KeeperError::Chain(
        "Feed account missing: run shadow-admin set-universe (sends init_feed + set_universe)"
            .into(),
    )
}

/// Every universe trader's weights, pre-checked with `shadow::combo::post_feed`
/// on a copy of the Feed account.
fn prepare_feed<X: Chain>(
    chain: &X,
    s: &mut SubmitStep,
    cluster_now: i64,
    quotes: &[Quote; ASSETS],
    traders: &[TraderSnapshot],
) -> Result<PreparedFeed, KeeperError> {
    let feed = chain.feed()?.ok_or_else(feed_missing)?;
    let config = chain
        .config()?
        .ok_or_else(|| KeeperError::Chain("Config account missing".into()))?;
    let prices = quotes.map(|q| q.price_1e8);
    let publish_times = quotes.map(|q| q.publish_time);
    let obs = observe_feed(feed.universe(), traders, prices, s.step_ts)?;
    s.universe_len = obs.slots.len();
    s.feed_missing = obs.missing;
    let input = FeedInput {
        step_ts: s.step_ts,
        prices,
        publish_times,
        weights: obs.weights,
    };
    let mut copy = feed.clone();
    shadow::combo::post_feed(&config, &chain.keeper_key(), &mut copy, &input, cluster_now)
        .map_err(|e| {
            KeeperError::State(format!("post_feed pre-check (not sent): {e:?} ({e})"))
        })?;
    Ok(PreparedFeed {
        tx: Tx::PostFeed {
            step_ts: s.step_ts,
            prices,
            publish_times,
            weights: Box::new(obs.weights),
        },
        obs,
    })
}

impl<P, T, C, X> SubmitKeeper<P, T, C, X>
where
    P: PriceSource,
    T: TraderSource,
    C: Clock,
    X: Chain,
{
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        prices: P,
        traders: T,
        clock: C,
        chain: X,
        store: Store,
        timing: RoundTiming,
        legacy: Option<DemoIndex>,
        combos: Option<ComboTiming>,
    ) -> Self {
        Self {
            prices,
            traders,
            clock,
            chain,
            store,
            timing,
            legacy,
            combos,
            owners: None,
        }
    }

    /// Starts, settles, expires and opens Index-1 rounds. Each failed call is a failure.
    fn rounds(&self, def: DemoIndex, s: &mut SubmitStep) -> Result<(), KeeperError> {
        let index = self.chain.index(def.chain_id)?.ok_or_else(|| {
            KeeperError::Chain(format!("index {} does not exist", def.chain_id))
        })?;
        let rounds: Vec<Round> = self
            .chain
            .rounds(def.chain_id)?
            .into_iter()
            .map(|(_, r)| r)
            .collect();
        let now = self.chain.now()?;
        for op in plan_round_ops(&index, &rounds, now, self.timing)? {
            let tx = op.tx(def.chain_id);
            match self.chain.send(&tx) {
                Ok(sig) => {
                    tracing::info!("step ts={} {} confirmed: {sig}", s.step_ts, tx.label());
                    s.ops.push((op, Ok(sig)));
                }
                Err(e) => {
                    s.ops.push((op, Err(e.to_string())));
                    s.fail(e.to_string());
                }
            }
        }
        Ok(())
    }

    fn write_mirror(
        &mut self,
        def: DemoIndex,
        rows: Option<&[TraderRow]>,
        ts: i64,
    ) -> Result<u64, KeeperError> {
        let index = self.chain.index(def.chain_id)?.ok_or_else(|| {
            KeeperError::Chain(format!("index {} does not exist", def.chain_id))
        })?;
        let rounds = self.chain.rounds(def.chain_id)?;
        let positions = self.chain.positions()?;
        let m = mirror(def, &index, &rounds, &positions)?;
        self.store.write_chain(&m, ts, rows)?;
        Ok(index.value)
    }

    fn send_combo(&self, s: &mut SubmitStep, tx: &Tx) -> Result<String, ()> {
        let label = tx.label();
        match self.chain.send(tx) {
            Ok(sig) => {
                tracing::info!("step ts={} {label} confirmed: {sig}", s.step_ts);
                s.combo_ops.push((label, Ok(sig.clone())));
                Ok(sig)
            }
            Err(e) => {
                s.combo_ops.push((label, Err(e.to_string())));
                s.fail(e.to_string());
                Err(())
            }
        }
    }

    /// True when the step reached its combo budget (`COMBO_OPS_BUDGET_SECS`).
    fn over_budget(&self, s: &SubmitStep) -> Result<bool, KeeperError> {
        let deadline = s
            .step_ts
            .checked_add(COMBO_OPS_BUDGET_SECS)
            .ok_or_else(|| KeeperError::Clock(format!("combo budget after {} overflows", s.step_ts)))?;
        Ok(self.clock.now()? >= deadline)
    }

    /// Sends `ops` in order until the step budget is reached; counts the rest
    /// as deferred.
    fn send_combo_ops(&self, ops: &[ComboOp], s: &mut SubmitStep) -> Result<(), KeeperError> {
        for (i, op) in ops.iter().enumerate() {
            if self.over_budget(s)? {
                s.combo_deferred += ops.len() - i;
                return Ok(());
            }
            let _ = self.send_combo(s, &op.tx());
        }
        Ok(())
    }

    /// Settles, starts and expires every combo round, then opens the preset
    /// rounds ahead (needs this step's weights), then starts the refund-only
    /// rounds. Each failed call is a failure. All of it stops at the step
    /// budget (`COMBO_OPS_BUDGET_SECS`), so the next `post_feed` is on time.
    fn combo_rounds(
        &mut self,
        timing: ComboTiming,
        obs: Option<&FeedObs>,
        s: &mut SubmitStep,
    ) -> Result<(), KeeperError> {
        let r = self.combo_rounds_in_budget(timing, obs, s);
        if s.combo_deferred > 0 {
            tracing::warn!(
                "step ts={}: {} combo call(s) deferred to the next step ({COMBO_OPS_BUDGET_SECS} s \
                 budget reached)",
                s.step_ts,
                s.combo_deferred
            );
        }
        r
    }

    fn combo_rounds_in_budget(
        &mut self,
        timing: ComboTiming,
        obs: Option<&FeedObs>,
        s: &mut SubmitStep,
    ) -> Result<(), KeeperError> {
        let feed = self.chain.feed()?.ok_or_else(feed_missing)?;
        let rounds = self.chain.combo_rounds()?;
        let now = self.chain.now()?;
        let (refund_starts, due): (Vec<ComboOp>, Vec<ComboOp>) = plan_combo_ops(&feed, &rounds, now)?
            .into_iter()
            .partition(|op| matches!(op, ComboOp::StartRefund { .. }));
        self.send_combo_ops(&due, s)?;
        let Some(obs) = obs else {
            tracing::warn!(
                "step ts={}: no weights this step, preset rounds not opened",
                s.step_ts
            );
            return self.send_combo_ops(&refund_starts, s);
        };
        let n = usize::try_from(feed.universe_len)
            .map_err(|_| KeeperError::Chain(format!("universe_len {}", feed.universe_len)))?;
        let weights = obs.weights.get(..n).ok_or_else(|| {
            KeeperError::Chain(format!("universe_len {n} exceeds the weights array"))
        })?;
        let on_chain: HashSet<Pubkey> = rounds.iter().map(|(k, _)| *k).collect();
        // The calls above took time: plan the opens against the clock now.
        let now = self.chain.now()?;
        let labels = self.store.preset_labels(now)?;
        for plan in plan_preset_opens(weights, &on_chain, &labels, now, timing)? {
            if matches!(plan, OpenPlan::Open { .. }) && self.over_budget(s)? {
                s.combo_deferred += 1;
                continue;
            }
            match plan {
                OpenPlan::Open {
                    preset,
                    members,
                    start_ts,
                    round,
                } => {
                    let tx = Tx::OpenComboRound {
                        members: members.clone(),
                        start_ts,
                        duration_secs: timing.round_secs,
                    };
                    if self.send_combo(s, &tx).is_ok() {
                        tracing::info!(
                            "step ts={} preset \"{}\" round {round} members {members:?} \
                             start {start_ts}",
                            s.step_ts,
                            preset.name()
                        );
                        if let Err(e) = self.store.record_preset(&round, preset.name(), start_ts) {
                            s.fail(format!("record preset {}: {e}", preset.name()));
                        }
                    }
                }
                OpenPlan::Label {
                    preset,
                    start_ts,
                    round,
                } => {
                    tracing::info!(
                        "step ts={} preset \"{}\" at {start_ts}: round {round} is already open \
                         with the same members; labelled",
                        s.step_ts,
                        preset.name()
                    );
                    if let Err(e) = self.store.record_preset(&round, preset.name(), start_ts) {
                        s.fail(format!("record preset {}: {e}", preset.name()));
                    }
                }
                OpenPlan::Skip {
                    preset,
                    start_ts,
                    reason,
                } => tracing::info!(
                    "step ts={} preset \"{}\" at {start_ts} not opened: {reason}",
                    s.step_ts,
                    preset.name()
                ),
            }
        }
        self.send_combo_ops(&refund_starts, s)
    }

    /// Owners of the universe traders for `epoch` (cached; read again only
    /// when `set_universe` changed the epoch).
    async fn owners_for(
        &mut self,
        epoch: u64,
        universe: &[Pubkey],
    ) -> Result<HashMap<Pubkey, Pubkey>, KeeperError> {
        if let Some((e, m)) = &self.owners {
            if *e == epoch {
                return Ok(m.clone());
            }
        }
        let m = self.traders.authorities(universe.to_vec()).await?;
        self.owners = Some((epoch, m.clone()));
        Ok(m)
    }

    /// Combo accounts, the off-chain replay and (after a confirmed `post_feed`)
    /// the universe rows, plus trader rows when the index flow did not write them.
    async fn write_combo_mirror(
        &mut self,
        s: &mut SubmitStep,
        confirmed_obs: Option<&FeedObs>,
        trader_rows: Option<&[TraderRow]>,
    ) -> Result<(), KeeperError> {
        let feed = self.chain.feed()?.ok_or_else(feed_missing)?;
        let rounds = self.chain.combo_rounds()?;
        let positions = self.chain.combo_positions()?;
        let m = combo_mirror(&feed, &rounds, &positions)?;
        for p in &m.problems {
            s.fail(p.clone());
        }
        let mut universe = None;
        if let Some(obs) = confirmed_obs {
            match self.owners_for(feed.universe_epoch, feed.universe()).await {
                Ok(owners) => match universe_rows(obs, &owners) {
                    Ok(rows) => universe = Some(rows),
                    Err(e) => s.fail(format!("universe rows: {e}")),
                },
                Err(e) => s.fail(format!("universe owners (rows not updated): {e}")),
            }
        }
        self.store.write_combos(
            &m,
            universe.as_deref().map(|u| (u, feed.universe_epoch)),
            s.step_ts,
            trader_rows,
        )
    }

    /// One step. Never returns early on a failure: rounds and the mirrors run
    /// even when `post_step` or `post_feed` failed, so deposits stay possible.
    pub async fn step(&mut self, step_ts: i64) -> SubmitStep {
        let mut s = SubmitStep::new(step_ts, self.legacy.is_some(), self.combos.is_some());
        let mut inputs = None;
        match wait_for_cluster(&self.chain, &self.clock, step_ts).await {
            Err(e) => {
                s.post_step = Err(e.to_string());
                if s.post_feed.is_some() {
                    s.post_feed = Some(Err(e.to_string()));
                }
                s.fail(format!("post_step/post_feed not sent: {e}"));
            }
            Ok(cluster_now) => match fetch_inputs(&self.prices, &self.traders, &mut s).await {
                Err(e) => {
                    s.post_step = Err(e.to_string());
                    if s.post_feed.is_some() {
                        s.post_feed = Some(Err(e.to_string()));
                    }
                    s.fail(format!("post_step/post_feed not sent: {e}"));
                }
                Ok((quotes, traders)) => inputs = Some((cluster_now, quotes, traders)),
            },
        }

        // Index 1: post_step.
        let mut index_rows = None;
        if let (Some(def), Some((now, quotes, traders))) = (self.legacy, &inputs) {
            match prepare(&self.chain, def, &mut s, *now, quotes, traders) {
                Err(e) => {
                    s.post_step = Err(e.to_string());
                    s.fail(format!("post_step not sent: {e}"));
                }
                Ok(p) => {
                    s.outcome = Some(p.outcome);
                    match self.chain.send(&p.tx) {
                        Ok(sig) => {
                            s.post_step = Ok(sig);
                            index_rows = Some(p.rows);
                        }
                        Err(e) => {
                            s.post_step = Err(e.to_string());
                            s.fail(e.to_string());
                        }
                    }
                }
            }
        }

        // Combos: post_feed.
        let mut obs = None;
        let mut feed_confirmed = false;
        if let (Some(_), Some((now, quotes, traders))) = (self.combos, &inputs) {
            match prepare_feed(&self.chain, &mut s, *now, quotes, traders) {
                Err(e) => {
                    s.post_feed = Some(Err(e.to_string()));
                    s.fail(format!("post_feed not sent: {e}"));
                }
                Ok(p) => {
                    match self.chain.send(&p.tx) {
                        Ok(sig) => {
                            s.post_feed = Some(Ok(sig));
                            feed_confirmed = true;
                        }
                        Err(e) => {
                            s.post_feed = Some(Err(e.to_string()));
                            s.fail(e.to_string());
                        }
                    }
                    obs = Some(p.obs);
                }
            }
        }

        // Round calls.
        if let Some(def) = self.legacy {
            if let Err(e) = self.rounds(def, &mut s) {
                s.fail(format!("rounds: {e}"));
            }
        }
        if let Some(timing) = self.combos {
            if let Err(e) = self.combo_rounds(timing, obs.as_ref(), &mut s) {
                s.fail(format!("combo rounds: {e}"));
            }
        }

        // Mirrors. Trader rows are written once: by the index mirror when its
        // post_step confirmed, else by the combo mirror when post_feed confirmed.
        if let Some(def) = self.legacy {
            match self.write_mirror(def, index_rows.as_deref(), step_ts) {
                Ok(v) => {
                    s.chain_value = Some(v);
                    if let (Ok(_), Some(o)) = (&s.post_step, s.outcome) {
                        if o.value != v {
                            s.fail(format!(
                                "chain value {v} differs from the pre-checked value {}",
                                o.value
                            ));
                        }
                    }
                }
                Err(e) => s.fail(format!("mirror to SQLite: {e}")),
            }
        }
        if self.combos.is_some() {
            let confirmed = obs.as_ref().filter(|_| feed_confirmed);
            let rows = if index_rows.is_some() {
                None
            } else {
                confirmed.map(|o| o.rows.as_slice())
            };
            if let Err(e) = self.write_combo_mirror(&mut s, confirmed, rows).await {
                s.fail(format!("combo mirror to SQLite: {e}"));
            }
        }
        s
    }

    /// Steps on every boundary; stops after `max_steps` attempts when given.
    pub async fn run(&mut self, max_steps: Option<u64>) -> Result<RunSummary, KeeperError> {
        let mut sum = RunSummary::default();
        loop {
            if max_steps.is_some_and(|m| sum.ok + sum.failed >= m) {
                return Ok(sum);
            }
            let t = next_boundary(self.clock.now()?)?;
            self.clock.sleep_until(t).await;
            let s = self.step(t).await;
            if s.ok() {
                sum.ok += 1;
                tracing::info!("{}", format_submit(&s, self.legacy));
            } else {
                sum.failed += 1;
                tracing::error!(
                    "step ts={t} FAILED ({} failure(s)): {}",
                    s.failures.len(),
                    format_submit(&s, self.legacy)
                );
            }
        }
    }
}

/// The one log line per submit step.
pub fn format_submit(s: &SubmitStep, legacy: Option<DemoIndex>) -> String {
    let mut out = format!("submit step ts={}", s.step_ts);
    if let Some(q) = &s.quotes {
        let _ = write!(out, " src={}", q[0].source);
        for (a, q) in ASSET_NAMES.iter().zip(q.iter()) {
            let _ = write!(
                out,
                " {a}={}(age {}s)",
                fixed(i128::from(q.price_1e8), 8),
                s.step_ts.saturating_sub(q.publish_time)
            );
        }
    }
    let _ = write!(out, " traders={}", s.trader_count);
    if let Some(def) = legacy {
        let _ = write!(out, " | {} missing={}", def.slug, s.missing_members);
        if let Some(w) = s.observed {
            let _ = write!(out, " obs={w:?}");
        }
        if let Some(o) = &s.outcome {
            let rho: [String; ASSETS] = o.rho.map(|x| fixed(i128::from(x), 7));
            let _ = write!(
                out,
                " lagged={:?} limit={} applied={:?} rho%=[{}]{}",
                o.lagged,
                o.limit_bps,
                o.applied,
                rho.join(","),
                if o.contiguous { "" } else { " gap" }
            );
        }
        if let Some(v) = s.chain_value {
            let _ = write!(
                out,
                " chain_value={}",
                fixed(i128::from(v), INDEX_ONE.ilog10())
            );
        }
        match &s.post_step {
            Ok(sig) => {
                let _ = write!(out, " post_step={sig}");
            }
            Err(e) => {
                let _ = write!(out, " post_step=FAILED({e})");
            }
        }
        for (op, r) in &s.ops {
            let _ = match r {
                Ok(sig) => write!(out, " {op:?}={sig}"),
                Err(_) => write!(out, " {op:?}=FAILED"),
            };
        }
    }
    if let Some(feed) = &s.post_feed {
        let _ = write!(
            out,
            " | feed universe={} missing={}",
            s.universe_len, s.feed_missing
        );
        let _ = match feed {
            Ok(sig) => write!(out, " post_feed={sig}"),
            Err(e) => write!(out, " post_feed=FAILED({e})"),
        };
        for (label, r) in &s.combo_ops {
            let _ = match r {
                Ok(sig) => write!(out, " {label}={sig}"),
                Err(_) => write!(out, " {label}=FAILED"),
            };
        }
        if s.combo_deferred > 0 {
            let _ = write!(out, " combo_deferred={}", s.combo_deferred);
        }
    }
    out
}
