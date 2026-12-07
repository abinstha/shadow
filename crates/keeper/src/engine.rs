//! One keeper step, without I/O.
//!
//! The index math runs through the program's own rule functions
//! (`shadow::rules::post_step`, `open_round`, `settle_round`) on an
//! in-memory copy of the on-chain `IndexAccount`. So the keeper's index value
//! is the value the program would store for the same inputs.
//!
//! A step is planned on a copy of the state. The caller writes the report to
//! the DB and only then commits the copy, so memory and DB never diverge.

use std::collections::HashMap;

use index_math::{basket_weights, Weights, ASSETS, STEP_SECS};
use phoenix_reader::{
    rank_top_by_equity, rank_top_by_tracked_open_size, weights_bps, TraderSnapshot,
};
use price_feed::Quote;
use shadow::constants::{MAX_PRICE_AGE_SECS, MAX_ROUND_SECS, MIN_ROUND_SECS, ROUND_SLOTS};
use shadow::rules::{self, StepInput, StepOutcome};
use shadow::state::{IndexAccount, Round, RoundSlot, RoundStatus as ChainStatus};
use solana_pubkey::Pubkey;

use crate::error::KeeperError;

/// Members per group index.
pub const MEMBERS: usize = 10;

/// Round length and spacing (`ROUND_SECS`, `ROUND_EVERY_SECS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundTiming {
    /// `open_round`'s `duration_secs`: a multiple of 60 in [300, 86_400].
    pub round_secs: u32,
    /// A round starts on every multiple of this.
    pub every_secs: i64,
}

impl RoundTiming {
    /// Demo default: a 10-minute round every 10 minutes, so a judge sees
    /// deposit -> settle -> claim in one sitting. Same as `ComboTiming::DEFAULT`.
    pub const DEMO: Self = Self {
        round_secs: 600,
        every_secs: 600,
    };

    /// Checks the duration with the program's own rule and that the rounds fit
    /// the index's round slots: live rounds, two rounds opened ahead and one
    /// ended round waiting for `settle_round`.
    pub fn new(round_secs: u32, every_secs: i64) -> Result<Self, KeeperError> {
        rules::check_round_duration(round_secs).map_err(|e| {
            KeeperError::Config(format!(
                "ROUND_SECS {round_secs}: {e} (a multiple of {STEP_SECS} in \
                 [{MIN_ROUND_SECS}, {MAX_ROUND_SECS}])"
            ))
        })?;
        if every_secs < STEP_SECS || every_secs % STEP_SECS != 0 {
            return Err(KeeperError::Config(format!(
                "ROUND_EVERY_SECS {every_secs}: must be a positive multiple of {STEP_SECS}"
            )));
        }
        let t = Self {
            round_secs,
            every_secs,
        };
        let need = t.slots_needed();
        if need > ROUND_SLOTS as i64 {
            return Err(KeeperError::Config(format!(
                "ROUND_SECS {round_secs} with ROUND_EVERY_SECS {every_secs} needs {need} round \
                 slots, the program has {ROUND_SLOTS}"
            )));
        }
        Ok(t)
    }

    /// Rounds that can hold a slot at once: ceil(round / every) live, two open
    /// ahead, one ended and not yet settled.
    pub fn slots_needed(self) -> i64 {
        let live = (i64::from(self.round_secs) + self.every_secs - 1) / self.every_secs;
        live + 3
    }

    /// First round start strictly after `ts`.
    pub fn next_start_after(self, ts: i64) -> Result<i64, KeeperError> {
        ts.checked_div(self.every_secs)
            .and_then(|q| q.checked_add(1))
            .and_then(|q| q.checked_mul(self.every_secs))
            .ok_or_else(|| KeeperError::State(format!("next round start after {ts} overflows")))
    }
}
/// Asset labels in weight order, as the `trader_positions.asset` column wants them.
pub const ASSET_NAMES: [&str; ASSETS] = ["SOL", "BTC", "ETH"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ranking {
    /// Σ |perp notional| over SOL, BTC and ETH only (`rank_top_by_tracked_open_size`).
    TrackedOpenSize,
    /// Equity (`rank_top_by_equity`).
    Equity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexDef {
    pub id: &'static str,
    pub name: &'static str,
    pub ranking: Ranking,
}

/// The two group indexes of PLAN.md. Ids match the API demo data.
pub const INDEXES: [IndexDef; 2] = [
    IndexDef {
        id: "top10-size",
        name: "Top 10 by open size",
        ranking: Ranking::TrackedOpenSize,
    },
    IndexDef {
        id: "top10-equity",
        name: "Top 10 by equity",
        ranking: Ranking::Equity,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundStatus {
    Open,
    Live,
    Settled,
}

impl RoundStatus {
    pub fn as_db(self) -> &'static str {
        match self {
            RoundStatus::Open => "open",
            RoundStatus::Live => "live",
            RoundStatus::Settled => "settled",
        }
    }
}

/// A simulated round (dry-run). `round_id` in the DB is `start_ts`, the same
/// value that seeds the on-chain Round PDA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimRound {
    pub start_ts: i64,
    pub end_ts: i64,
    pub status: RoundStatus,
    pub start_value: Option<u64>,
    pub final_return: Option<i64>,
}

/// One index: the program's account copy plus keeper-side state.
#[derive(Debug, Clone)]
pub struct IndexState {
    pub def: IndexDef,
    pub account: IndexAccount,
    /// Members, ranked at the first step of a fresh index and then frozen.
    pub members: Vec<Pubkey>,
    /// Rounds not yet settled.
    pub rounds: Vec<SimRound>,
    /// Last step written before a restart (0 for a fresh index). The next
    /// step must be later. The account itself restarts with `last_step_ts = 0`.
    pub resumed_after_ts: i64,
}

impl IndexState {
    pub fn fresh(def: IndexDef, id: u64) -> Self {
        Self {
            def,
            account: IndexAccount::fresh(id, 0),
            members: Vec::new(),
            rounds: Vec::new(),
            resumed_after_ts: 0,
        }
    }

    /// State after a restart: value from the DB, unsettled rounds re-registered
    /// in the account's round slots. Weight ring and last prices are not
    /// stored, so the account restarts with `last_step_ts = 0`: the program
    /// treats the next step as a first step (rho = 0, value unchanged, zero
    /// weights for two steps), like a gap. Keeping `last_step_ts` instead would
    /// make a restart at `last + 60` look contiguous and fail on the zero last
    /// prices. `resumed_after_ts` keeps the "step after last" check.
    pub fn resumed(
        def: IndexDef,
        id: u64,
        value: u64,
        last_step_ts: i64,
        members: Vec<Pubkey>,
        rounds: Vec<SimRound>,
    ) -> Result<Self, KeeperError> {
        let mut st = Self::fresh(def, id);
        st.account.value = value;
        st.resumed_after_ts = last_step_ts;
        st.members = members;
        if rounds.len() > ROUND_SLOTS {
            return Err(KeeperError::DbContents(format!(
                "index {}: {} unsettled rounds exceed {ROUND_SLOTS} slots",
                def.id,
                rounds.len()
            )));
        }
        for (slot, r) in st.account.rounds.iter_mut().zip(&rounds) {
            let has_start = match (r.status, r.start_value) {
                (RoundStatus::Open, None) => 0,
                (RoundStatus::Live, Some(_)) => 1,
                _ => {
                    return Err(KeeperError::DbContents(format!(
                        "index {} round {}: status {:?} with start_value {:?}",
                        def.id, r.start_ts, r.status, r.start_value
                    )))
                }
            };
            *slot = RoundSlot {
                start_ts: r.start_ts,
                end_ts: r.end_ts,
                start_value: r.start_value.unwrap_or(0),
                end_value: 0,
                used: 1,
                has_start,
                has_end: 0,
                _pad: [0; 5],
            };
        }
        st.rounds = rounds;
        Ok(st)
    }
}

/// Inputs fetched for one step.
#[derive(Debug, Clone, Copy)]
pub struct StepInputs<'a> {
    pub step_ts: i64,
    /// Clock after the fetches. Plays the role of the cluster clock.
    pub now: i64,
    pub quotes: [Quote; ASSETS],
    pub traders: &'a [TraderSnapshot],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionRow {
    pub asset: &'static str,
    /// Signed size at 1e8.
    pub base_size_1e8: i64,
    /// Signed notional at Phoenix mark, USD at 1e6 (quote lots).
    pub notional: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraderRow {
    pub pubkey: Pubkey,
    /// USD at 1e6 (quote lots).
    pub equity: i64,
    pub weights: Weights,
    pub positions: Vec<PositionRow>,
}

#[derive(Debug, Clone)]
pub struct IndexStep {
    pub id: &'static str,
    pub name: &'static str,
    pub members: Vec<Pubkey>,
    pub members_changed: bool,
    /// Members not in this snapshot; they count as zero weights.
    pub missing_members: usize,
    /// Basket of member weights observed at this step (applies at step + 2).
    pub observed: Weights,
    pub outcome: StepOutcome,
    /// Rounds whose row changed this step (opened, started or settled).
    pub round_changes: Vec<SimRound>,
    pub live_rounds: usize,
}

#[derive(Debug, Clone)]
pub struct StepReport {
    pub step_ts: i64,
    pub now: i64,
    pub quotes: [Quote; ASSETS],
    pub trader_count: usize,
    pub traders: Vec<TraderRow>,
    /// Traders left out of the trader tables this step, with the reason.
    pub skipped: Vec<(Pubkey, String)>,
    pub indexes: Vec<IndexStep>,
}

#[derive(Debug, Clone)]
pub struct Engine {
    pub indexes: Vec<IndexState>,
    pub timing: RoundTiming,
}

impl Engine {
    pub fn new(indexes: Vec<IndexState>, timing: RoundTiming) -> Self {
        Self { indexes, timing }
    }

    /// Plan one step on a copy of the state. Nothing changes until [`Engine::commit`].
    pub fn plan(&self, inp: &StepInputs<'_>) -> Result<(Vec<IndexState>, StepReport), KeeperError> {
        // Same bound as the program's post_step, checked first so the error
        // names the asset and its age. Stale prices also feed trader weights.
        check_fresh(&inp.quotes, inp.step_ts)?;
        let prices = inp.quotes.map(|q| q.price_1e8);
        let publish_times = inp.quotes.map(|q| q.publish_time);

        let mut rows = Vec::with_capacity(inp.traders.len());
        let mut skipped = Vec::new();
        let mut weights: HashMap<Pubkey, Result<Weights, String>> = HashMap::new();
        for t in inp.traders {
            match trader_row(t, prices) {
                Ok(row) => {
                    weights.insert(t.trader, Ok(row.weights));
                    rows.push(row);
                }
                Err(e) => {
                    weights.insert(t.trader, Err(e.to_string()));
                    skipped.push((t.trader, e.to_string()));
                }
            }
        }

        let mut next = self.indexes.clone();
        let mut steps = Vec::with_capacity(next.len());
        for st in next.iter_mut() {
            steps.push(step_one(
                st,
                inp,
                prices,
                publish_times,
                &weights,
                self.timing,
            )?);
        }
        let report = StepReport {
            step_ts: inp.step_ts,
            now: inp.now,
            quotes: inp.quotes,
            trader_count: inp.traders.len(),
            traders: rows,
            skipped,
            indexes: steps,
        };
        Ok((next, report))
    }

    pub fn commit(&mut self, next: Vec<IndexState>) {
        self.indexes = next;
    }
}

/// Every quote must be published at most `MAX_PRICE_AGE_SECS` (the program's
/// bound) before `ref_ts`: the step time in a step, the clock at startup.
pub fn check_fresh(quotes: &[Quote; ASSETS], ref_ts: i64) -> Result<(), KeeperError> {
    for (asset, q) in ASSET_NAMES.iter().zip(quotes) {
        let age = ref_ts.checked_sub(q.publish_time).ok_or_else(|| {
            KeeperError::State(format!(
                "{asset} price age {ref_ts} - {} overflows",
                q.publish_time
            ))
        })?;
        if age > MAX_PRICE_AGE_SECS {
            return Err(KeeperError::StalePrice {
                asset,
                source_name: q.source,
                publish_time: q.publish_time,
                ref_ts,
                age,
                max_age: MAX_PRICE_AGE_SECS,
            });
        }
    }
    Ok(())
}

/// Weights and table rows for one trader. Prices are the step's price source.
pub fn trader_row(t: &TraderSnapshot, prices: [u64; ASSETS]) -> Result<TraderRow, KeeperError> {
    let weights = weights_bps(t, prices)?;
    let mut positions = Vec::new();
    for p in &t.positions {
        let Some(asset) = ASSET_NAMES.iter().copied().find(|s| *s == p.symbol) else {
            continue;
        };
        if p.base_lots == 0 {
            continue;
        }
        // One base unit = 10^bld base lots, so size_1e8 = base_lots × 10^(8 − bld).
        let exp = 8i32 - i32::from(p.base_lot_decimals);
        let exp = u32::try_from(exp).map_err(|_| KeeperError::Trader {
            trader: t.trader,
            detail: format!(
                "{asset} base_lot_decimals {} > 8: size is not exact at 1e8",
                p.base_lot_decimals
            ),
        })?;
        let factor = 10i64.checked_pow(exp).ok_or_else(|| KeeperError::Trader {
            trader: t.trader,
            detail: format!("{asset} size scale 10^{exp} overflows"),
        })?;
        let base_size_1e8 = p
            .base_lots
            .checked_mul(factor)
            .ok_or_else(|| KeeperError::Trader {
                trader: t.trader,
                detail: format!("{asset} size {} lots overflows at 1e8", p.base_lots),
            })?;
        positions.push(PositionRow {
            asset,
            base_size_1e8,
            notional: p.notional_quote_lots,
        });
    }
    Ok(TraderRow {
        pubkey: t.trader,
        equity: t.equity_quote_lots,
        weights,
        positions,
    })
}

fn program_err(
    index: &'static str,
    op: &'static str,
) -> impl FnOnce(shadow::error::ShadowError) -> KeeperError {
    move |e| KeeperError::Program {
        index,
        op,
        detail: format!("{e:?} ({e})"),
    }
}

fn rank(def: &IndexDef, traders: &[TraderSnapshot]) -> Result<Vec<Pubkey>, KeeperError> {
    let ranked = match def.ranking {
        Ranking::TrackedOpenSize => rank_top_by_tracked_open_size(traders, MEMBERS)?,
        Ranking::Equity => rank_top_by_equity(traders, MEMBERS)?,
    };
    Ok(ranked.iter().map(|t| t.trader).collect())
}

fn step_one(
    st: &mut IndexState,
    inp: &StepInputs<'_>,
    prices: [u64; ASSETS],
    publish_times: [i64; ASSETS],
    weights: &HashMap<Pubkey, Result<Weights, String>>,
    timing: RoundTiming,
) -> Result<IndexStep, KeeperError> {
    let id = st.def.id;
    let t = inp.step_ts;
    if t % STEP_SECS != 0 {
        return Err(KeeperError::State(format!(
            "step_ts {t} is not a multiple of {STEP_SECS}"
        )));
    }
    if t <= st.resumed_after_ts {
        return Err(KeeperError::State(format!(
            "index {id}: step_ts {t} is not after the last stored step {}",
            st.resumed_after_ts
        )));
    }

    // Members freeze for the life of the index. Up to 24 live rounds share one
    // index value, and weights apply LAG_STEPS after they are observed, so any
    // re-rank would change the members of rounds already live (PLAN: members
    // freeze at round start). Rank once, when there is no member set yet.
    let mut members_changed = false;
    if st.members.is_empty() {
        st.members = rank(&st.def, inp.traders)?;
        members_changed = true;
    }
    if st.members.is_empty() {
        return Err(KeeperError::State(format!(
            "index {id}: snapshot has no traders to rank"
        )));
    }

    let mut member_w = Vec::with_capacity(st.members.len());
    let mut missing_members = 0usize;
    for m in &st.members {
        match weights.get(m) {
            // A frozen member that left the active set (GTI) has no snapshot.
            // It counts as zero exposure; the step log reports the count.
            None => {
                missing_members += 1;
                member_w.push([0; ASSETS]);
            }
            Some(Ok(w)) => member_w.push(*w),
            Some(Err(detail)) => {
                return Err(KeeperError::Member {
                    index: id,
                    trader: *m,
                    detail: detail.clone(),
                })
            }
        }
    }
    let observed = basket_weights(&member_w).map_err(|err| KeeperError::Math {
        index: id,
        op: "basket_weights",
        err,
    })?;

    let outcome = rules::post_step(
        &mut st.account,
        &StepInput {
            step_ts: t,
            observed_weights: observed,
            prices,
            publish_times,
        },
        inp.now,
    )
    .map_err(program_err(id, "post_step"))?;

    // Rounds, in the order the keeper would send them after post_step:
    // start rounds that reached start_ts, settle rounds that reached end_ts,
    // then open the next round (every `timing.every_secs`).
    let mut round_changes = Vec::new();
    for r in st.rounds.iter_mut() {
        if r.status == RoundStatus::Open && r.start_ts <= t {
            // Dry-run treats every round as matched on both sides. With an empty
            // side the program would settle it refund-only at start instead.
            let slot = st
                .account
                .rounds
                .iter()
                .find(|s| s.used == 1 && s.start_ts == r.start_ts)
                .ok_or_else(|| {
                    KeeperError::State(format!("index {id}: round {} has no slot", r.start_ts))
                })?;
            if slot.has_start != 1 {
                return Err(program_err(id, "start_round")(
                    shadow::error::ShadowError::StartValueMissing,
                ));
            }
            r.start_value = Some(slot.start_value);
            r.status = RoundStatus::Live;
            round_changes.push(*r);
        }
        if r.status == RoundStatus::Live && r.end_ts <= t {
            let start_value = r.start_value.ok_or_else(|| {
                KeeperError::State(format!(
                    "index {id}: live round {} without start value",
                    r.start_ts
                ))
            })?;
            let mut round = Round::new(Default::default(), r.start_ts, r.end_ts, 0);
            round.status = ChainStatus::Live;
            round.start_value = start_value;
            rules::settle_round(&mut st.account, &mut round)
                .map_err(program_err(id, "settle_round"))?;
            r.final_return = Some(round.final_return);
            r.status = RoundStatus::Settled;
            round_changes.push(*r);
        }
    }
    st.rounds.retain(|r| r.status != RoundStatus::Settled);

    let next_start = timing.next_start_after(t)?;
    if !st.rounds.iter().any(|r| r.start_ts == next_start) {
        let end_ts = rules::open_round(&mut st.account, next_start, timing.round_secs, inp.now)
            .map_err(program_err(id, "open_round"))?;
        let r = SimRound {
            start_ts: next_start,
            end_ts,
            status: RoundStatus::Open,
            start_value: None,
            final_return: None,
        };
        st.rounds.push(r);
        round_changes.push(r);
    }
    let live_rounds = st
        .rounds
        .iter()
        .filter(|r| r.status == RoundStatus::Live)
        .count();

    Ok(IndexStep {
        id,
        name: st.def.name,
        members: st.members.clone(),
        members_changed,
        missing_members,
        observed,
        outcome,
        round_changes,
        live_rounds,
    })
}
