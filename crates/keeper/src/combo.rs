//! Round 3 (open combos), keeper side, without I/O.
//!
//! - **Feed input:** every universe trader's weights for `post_feed`.
//! - **Presets:** "Top 10", "Top 5", "Biggest longs", "Biggest shorts" and their members.
//! - **Planning:** which combo calls are due (start, settle, expire) for every
//!   ComboRound account, and which preset rounds to open ahead.
//! - **Mirror:** SQLite rows, including the off-chain replay for charts. The
//!   replay is the program's own `shadow::combo::replay`; the on-chain settle
//!   stays the source of truth.

use std::collections::{HashMap, HashSet};

use index_math::{matched_amount, round_return, Weights, ASSETS, INDEX_ONE, STEP_SECS};
use phoenix_reader::TraderSnapshot;
use shadow::combo as rules;
use shadow::constants::{
    COMBO_MAX_LEAD_SECS, COMBO_MAX_MEMBERS, COMBO_MAX_SECS, COMBO_MIN_MEMBERS, COMBO_MIN_SECS,
    EXPIRE_AFTER_SECS, UNIVERSE_MAX,
};
use shadow::state::{ComboPosition, ComboRound, Feed, RoundStatus, Side};
use solana_pubkey::Pubkey;

use crate::chain::Tx;
use crate::engine::{trader_row, TraderRow};
use crate::error::KeeperError;
use crate::submit::OPEN_MARGIN_SECS;

// ---------------------------------------------------------------- timing

/// Combo round length and spacing (`ROUND_SECS`, `ROUND_EVERY_SECS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComboTiming {
    /// `open_combo_round`'s `duration_secs`: a multiple of 60 in [300, 1200].
    pub round_secs: u32,
    /// A preset round starts on every multiple of this.
    pub every_secs: i64,
}

impl ComboTiming {
    /// A 10-minute round every 10 minutes.
    pub const DEFAULT: Self = Self {
        round_secs: 600,
        every_secs: 600,
    };

    /// Duration by the program's own rule (`check_combo_duration`). The keeper
    /// opens the next two starts, so `2 × every_secs` must fit
    /// `COMBO_MAX_LEAD_SECS` (`every_secs <= 1800`).
    pub fn new(round_secs: u32, every_secs: i64) -> Result<Self, KeeperError> {
        rules::check_combo_duration(round_secs).map_err(|e| {
            KeeperError::Config(format!(
                "ROUND_SECS {round_secs}: {e} (combo rounds: a multiple of {STEP_SECS} in \
                 [{COMBO_MIN_SECS}, {COMBO_MAX_SECS}])"
            ))
        })?;
        let max_every = COMBO_MAX_LEAD_SECS / 2;
        if every_secs < STEP_SECS || every_secs % STEP_SECS != 0 || every_secs > max_every {
            return Err(KeeperError::Config(format!(
                "ROUND_EVERY_SECS {every_secs}: must be a multiple of {STEP_SECS} in \
                 [{STEP_SECS}, {max_every}] (two starts ahead must fit the program's \
                 {COMBO_MAX_LEAD_SECS} s lead limit)"
            )));
        }
        Ok(Self {
            round_secs,
            every_secs,
        })
    }

    /// First round start strictly after `ts`.
    pub fn next_start_after(self, ts: i64) -> Result<i64, KeeperError> {
        ts.checked_div(self.every_secs)
            .and_then(|q| q.checked_add(1))
            .and_then(|q| q.checked_mul(self.every_secs))
            .ok_or_else(|| KeeperError::State(format!("next combo start after {ts} overflows")))
    }
}

// ---------------------------------------------------------------- presets

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Universe slots 0..10 (the universe is ranked by net exposure, Σ|w|).
    Top10,
    /// Universe slots 0..5.
    Top5,
    /// Up to 10 traders with the largest net direction > 0 (w_sol + w_btc + w_eth).
    BiggestLongs,
    /// Up to 10 traders with the most negative net direction.
    BiggestShorts,
}

pub const PRESETS: [Preset; 4] = [
    Preset::Top10,
    Preset::Top5,
    Preset::BiggestLongs,
    Preset::BiggestShorts,
];

impl Preset {
    pub fn name(self) -> &'static str {
        match self {
            Preset::Top10 => "Top 10",
            Preset::Top5 => "Top 5",
            Preset::BiggestLongs => "Biggest longs",
            Preset::BiggestShorts => "Biggest shorts",
        }
    }
}

/// Net direction in bps: `w_sol + w_btc + w_eth` (signed).
pub fn net_direction_bps(w: &Weights) -> i64 {
    w.iter().map(|x| i64::from(*x)).sum()
}

fn slot_u8(i: usize) -> Result<u8, String> {
    u8::try_from(i).map_err(|_| format!("universe slot {i} does not fit u8"))
}

/// Members (universe slots, ascending) of `preset`, from the weights of every
/// universe slot. Too few qualifying traders is an error with the count; the
/// preset is never filled with other traders.
pub fn preset_members(preset: Preset, weights: &[Weights]) -> Result<Vec<u8>, String> {
    let top = |n: usize| -> Result<Vec<u8>, String> {
        if weights.len() < n {
            return Err(format!(
                "universe has {} traders, {} needs {n}",
                weights.len(),
                preset.name()
            ));
        }
        (0..n).map(slot_u8).collect()
    };
    let by_direction = |long: bool| -> Result<Vec<u8>, String> {
        let mut c: Vec<(usize, i64)> = weights
            .iter()
            .enumerate()
            .map(|(i, w)| (i, net_direction_bps(w)))
            .filter(|(_, d)| if long { *d > 0 } else { *d < 0 })
            .collect();
        if c.len() < COMBO_MIN_MEMBERS {
            return Err(format!(
                "only {} universe traders are net {} (need {COMBO_MIN_MEMBERS})",
                c.len(),
                if long { "long" } else { "short" }
            ));
        }
        // Largest |direction| first; ties by lower slot.
        c.sort_by(|a, b| b.1.abs().cmp(&a.1.abs()).then(a.0.cmp(&b.0)));
        let mut m = c
            .into_iter()
            .take(COMBO_MAX_MEMBERS)
            .map(|(i, _)| slot_u8(i))
            .collect::<Result<Vec<u8>, String>>()?;
        m.sort_unstable();
        Ok(m)
    };
    match preset {
        Preset::Top10 => top(10),
        Preset::Top5 => top(5),
        Preset::BiggestLongs => by_direction(true),
        Preset::BiggestShorts => by_direction(false),
    }
}

// ---------------------------------------------------------------- feed input

/// One universe slot as observed at a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniverseObs {
    pub slot: u8,
    pub trader: Pubkey,
    /// `None` when the trader is not in the active set (weights are then 0).
    pub equity: Option<i64>,
    pub weights: Weights,
}

/// Everything one `post_feed` needs, plus the rows to write when it confirms.
#[derive(Debug, Clone)]
pub struct FeedObs {
    /// Per universe slot; slots >= universe_len are 0.
    pub weights: [Weights; UNIVERSE_MAX],
    pub slots: Vec<UniverseObs>,
    /// Universe traders not in the active set (zero weights).
    pub missing: usize,
    /// Trader rows (single-trader pages) of every snapshot trader with usable weights.
    pub rows: Vec<TraderRow>,
}

/// Weights of every universe trader at `prices`.
///
/// - **Not in the snapshot:** the trader left the active set; zero exposure
///   (counted in `missing`), as for a frozen index member.
/// - **Unusable weights for a universe trader:** an error. `post_feed` is not
///   sent; the next step is a gap for every combo.
/// - **Unusable weights for another trader:** that trader's row is left out (logged).
pub fn observe_feed(
    universe: &[Pubkey],
    traders: &[TraderSnapshot],
    prices: [u64; ASSETS],
    step_ts: i64,
) -> Result<FeedObs, KeeperError> {
    if universe.len() > UNIVERSE_MAX {
        return Err(KeeperError::Chain(format!(
            "feed universe has {} traders, the program allows {UNIVERSE_MAX}",
            universe.len()
        )));
    }
    let mut rows = Vec::with_capacity(traders.len());
    let mut by_trader: HashMap<Pubkey, Result<TraderRow, String>> = HashMap::new();
    for t in traders {
        match trader_row(t, prices) {
            Ok(row) => {
                by_trader.insert(t.trader, Ok(row.clone()));
                rows.push(row);
            }
            Err(e) => {
                tracing::warn!("step ts={step_ts} trader {} left out: {e}", t.trader);
                by_trader.insert(t.trader, Err(e.to_string()));
            }
        }
    }
    let mut weights = [[0i32; ASSETS]; UNIVERSE_MAX];
    let mut slots = Vec::with_capacity(universe.len());
    let mut missing = 0;
    for (i, u) in universe.iter().enumerate() {
        let slot = slot_u8(i).map_err(KeeperError::State)?;
        let (equity, w) = match by_trader.get(u) {
            None => {
                missing += 1;
                (None, [0; ASSETS])
            }
            Some(Ok(row)) => (Some(row.equity), row.weights),
            Some(Err(detail)) => {
                return Err(KeeperError::Trader {
                    trader: *u,
                    detail: format!("universe slot {slot}: {detail}"),
                })
            }
        };
        weights[i] = w;
        slots.push(UniverseObs {
            slot,
            trader: *u,
            equity,
            weights: w,
        });
    }
    Ok(FeedObs {
        weights,
        slots,
        missing,
        rows,
    })
}

// ---------------------------------------------------------------- round calls

/// A combo round call the keeper makes after `post_feed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComboOp {
    Settle { round: Pubkey, start_ts: i64 },
    /// Start of a round with both sides funded: it goes Live and must settle
    /// before the ring passes.
    Start { round: Pubkey, start_ts: i64 },
    Expire { round: Pubkey, start_ts: i64 },
    /// Start of a round with an empty side: it becomes refund-only. No money
    /// depends on when it is sent (anyone can open such rounds for free).
    StartRefund { round: Pubkey, start_ts: i64 },
}

impl ComboOp {
    pub fn tx(self) -> Tx {
        match self {
            ComboOp::Settle { round, .. } => Tx::SettleComboRound { round },
            ComboOp::Start { round, .. } | ComboOp::StartRefund { round, .. } => {
                Tx::StartComboRound { round }
            }
            ComboOp::Expire { round, .. } => Tx::ExpireComboRound { round },
        }
    }
}

fn rule_state(round: &Pubkey, what: &str) -> impl FnOnce(shadow::error::ShadowError) -> KeeperError {
    let ctx = format!("combo round {round}: {what}");
    move |e| KeeperError::State(format!("{ctx}: {e:?} ({e})"))
}

/// Calls due at cluster time `now` for every combo round (preset or user-made),
/// in priority order: settles, funded starts, expiries, refund-only starts.
/// Each list is sorted by start.
///
/// - **Start:** an Open round at or after `start_ts` with both sides funded.
/// - **StartRefund:** an Open round at or after `start_ts` with an empty side
///   (`start_combo_round` makes it refund-only). Last, because anyone can open
///   empty rounds for free.
/// - **Settle:** a Live round that `settle_combo_round` accepts
///   (`combo::can_settle`: the feed reached `end_ts`, the ring still holds `start_ts − 2 steps`).
/// - **Expire:** a Live round that cannot settle, when the ring passed
///   `start_ts − 2 steps` or 24 h passed after `end_ts`.
pub fn plan_combo_ops(
    feed: &Feed,
    rounds: &[(Pubkey, ComboRound)],
    now: i64,
) -> Result<Vec<ComboOp>, KeeperError> {
    let mut sorted: Vec<&(Pubkey, ComboRound)> = rounds.iter().collect();
    sorted.sort_by_key(|(k, r)| (r.start_ts, k.to_bytes()));
    let (mut settle, mut start, mut expire, mut refund) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (k, r) in sorted {
        let (round, start_ts) = (*k, r.start_ts);
        match r.status {
            RoundStatus::Open if now >= r.start_ts => {
                if r.back_total.min(r.fade_total) > 0 {
                    start.push(ComboOp::Start { round, start_ts });
                } else {
                    refund.push(ComboOp::StartRefund { round, start_ts });
                }
            }
            RoundStatus::Live => {
                if rules::can_settle(feed, r).map_err(rule_state(k, "can_settle"))? {
                    settle.push(ComboOp::Settle { round, start_ts });
                } else {
                    let passed =
                        rules::ring_passed(feed, r.start_ts).map_err(rule_state(k, "ring_passed"))?;
                    let deadline = r.end_ts.checked_add(EXPIRE_AFTER_SECS).ok_or_else(|| {
                        KeeperError::State(format!("combo round {k}: expiry overflows"))
                    })?;
                    if passed || now >= deadline {
                        expire.push(ComboOp::Expire { round, start_ts });
                    }
                }
            }
            _ => {}
        }
    }
    settle.extend(start);
    settle.extend(expire);
    settle.extend(refund);
    Ok(settle)
}

// ---------------------------------------------------------------- preset opens

/// A preset name already given to a round (`combo_presets` table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetLabel {
    pub round: Pubkey,
    pub name: String,
    pub start_ts: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenPlan {
    /// Send `open_combo_round` and record the preset name.
    Open {
        preset: Preset,
        members: Vec<u8>,
        start_ts: i64,
        round: Pubkey,
    },
    /// The same members at the same start are already open on chain (a user or
    /// an earlier keeper run opened them): record the preset name only.
    Label {
        preset: Preset,
        start_ts: i64,
        round: Pubkey,
    },
    /// No round for this preset at this start (too few traders, or the same
    /// members as another preset, which share one round).
    Skip {
        preset: Preset,
        start_ts: i64,
        reason: String,
    },
}

impl OpenPlan {
    pub fn start_ts(&self) -> i64 {
        match self {
            OpenPlan::Open { start_ts, .. }
            | OpenPlan::Label { start_ts, .. }
            | OpenPlan::Skip { start_ts, .. } => *start_ts,
        }
    }

    pub fn preset(&self) -> Preset {
        match self {
            OpenPlan::Open { preset, .. }
            | OpenPlan::Label { preset, .. }
            | OpenPlan::Skip { preset, .. } => *preset,
        }
    }
}

/// Preset rounds for the next two starts after `now` (so the next round of
/// each preset is open at least one full period before it starts). A start
/// within `OPEN_MARGIN_SECS` of `now`, or beyond `COMBO_MAX_LEAD_SECS`, is not
/// planned. A preset that already has a label at a start gets nothing.
///
/// `weights`: every universe slot (`universe_len` entries). `on_chain`: every
/// ComboRound address. `labels`: preset names already recorded.
pub fn plan_preset_opens(
    weights: &[Weights],
    on_chain: &HashSet<Pubkey>,
    labels: &[PresetLabel],
    now: i64,
    timing: ComboTiming,
) -> Result<Vec<OpenPlan>, KeeperError> {
    let first = timing.next_start_after(now)?;
    let second = first
        .checked_add(timing.every_secs)
        .ok_or_else(|| KeeperError::State(format!("combo start after {first} overflows")))?;
    let mut out = Vec::new();
    for start_ts in [first, second] {
        let lead = start_ts - now;
        if !(OPEN_MARGIN_SECS..=COMBO_MAX_LEAD_SECS).contains(&lead) {
            continue;
        }
        let mut taken: HashMap<Pubkey, String> = labels
            .iter()
            .filter(|l| l.start_ts == start_ts)
            .map(|l| (l.round, l.name.clone()))
            .collect();
        for preset in PRESETS {
            if labels
                .iter()
                .any(|l| l.start_ts == start_ts && l.name == preset.name())
            {
                continue;
            }
            let members = match preset_members(preset, weights) {
                Ok(m) => m,
                Err(reason) => {
                    out.push(OpenPlan::Skip {
                        preset,
                        start_ts,
                        reason,
                    });
                    continue;
                }
            };
            let round = shadow_client::combo_round_pda(&members, start_ts).0;
            if let Some(other) = taken.get(&round) {
                out.push(OpenPlan::Skip {
                    preset,
                    start_ts,
                    reason: format!("same members as {other}"),
                });
                continue;
            }
            taken.insert(round, preset.name().to_string());
            if on_chain.contains(&round) {
                out.push(OpenPlan::Label {
                    preset,
                    start_ts,
                    round,
                });
            } else {
                out.push(OpenPlan::Open {
                    preset,
                    members,
                    start_ts,
                    round,
                });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- mirror

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniverseRow {
    pub slot: u8,
    pub pubkey: Pubkey,
    pub authority: Pubkey,
    pub equity: Option<i64>,
    pub weights: Weights,
    /// Σ|w| in bps.
    pub net_exposure_bps: i64,
}

/// Universe rows from a confirmed feed step and the owners of the epoch.
/// A universe trader without an owner is an error.
pub fn universe_rows(
    obs: &FeedObs,
    owners: &HashMap<Pubkey, Pubkey>,
) -> Result<Vec<UniverseRow>, KeeperError> {
    obs.slots
        .iter()
        .map(|s| {
            let authority = owners.get(&s.trader).copied().ok_or_else(|| {
                KeeperError::State(format!("universe trader {} has no owner", s.trader))
            })?;
            Ok(UniverseRow {
                slot: s.slot,
                pubkey: s.trader,
                authority,
                equity: s.equity,
                weights: s.weights,
                net_exposure_bps: phoenix_reader::net_exposure_bps(&s.weights),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComboRoundRow {
    pub address: Pubkey,
    pub members: Vec<u8>,
    pub universe_epoch: u64,
    pub opener: Pubkey,
    pub start_ts: i64,
    pub end_ts: i64,
    pub status: &'static str,
    pub back_total: u64,
    pub fade_total: u64,
    pub matched_total: u64,
    pub refund_only: bool,
    /// Settled by replay: the on-chain end value. `None` otherwise.
    pub end_value: Option<u64>,
    /// `None` until settled (0 when refund-only).
    pub final_return: Option<i64>,
    /// Last replayed step and its return (1e9). `None` when this step could not
    /// replay the round (open, refund-only, or the ring passed): the DB keeps
    /// the last value it had.
    pub live: Option<(i64, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComboPositionRow {
    pub address: Pubkey,
    pub owner: Pubkey,
    pub round: Pubkey,
    pub side: &'static str,
    pub amount: u64,
    pub offset: u64,
    /// `None` until the round starts.
    pub matched: Option<u64>,
    pub claimed: bool,
    /// Matched payout plus refund (`combo_claim_amount`); `None` until settled.
    pub payout: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComboMirror {
    pub rounds: Vec<ComboRoundRow>,
    /// `(round, ts, value)` from the off-chain replay; starts at `(start_ts, INDEX_ONE)`.
    pub history: Vec<(Pubkey, i64, u64)>,
    pub positions: Vec<ComboPositionRow>,
    /// Inconsistencies (each fails the step): replay differs from the on-chain
    /// end value, or a position without its round.
    pub problems: Vec<String>,
}

fn status_db(s: RoundStatus) -> &'static str {
    match s {
        RoundStatus::Open => "open",
        RoundStatus::Live => "live",
        RoundStatus::Settled => "settled",
    }
}

/// Rows for the API from the Feed, every ComboRound and every ComboPosition.
pub fn combo_mirror(
    feed: &Feed,
    rounds: &[(Pubkey, ComboRound)],
    positions: &[(Pubkey, ComboPosition)],
) -> Result<ComboMirror, KeeperError> {
    let mut m = ComboMirror::default();
    let mut by_key: HashMap<Pubkey, &ComboRound> = HashMap::new();
    for (k, r) in rounds {
        by_key.insert(*k, r);
        let settled = r.status == RoundStatus::Settled;
        let mut live = None;
        let replayable = r.status != RoundStatus::Open
            && !r.refund_only
            && r.universe_epoch == feed.universe_epoch
            && !rules::ring_passed(feed, r.start_ts).map_err(rule_state(k, "ring_passed"))?;
        if replayable {
            let to = feed.last_ts.min(r.end_ts);
            let mut points = vec![(r.start_ts, INDEX_ONE)];
            if to > r.start_ts {
                let out = rules::replay(feed, r.members(), r.start_ts, to, |t, v| {
                    points.push((t, v))
                })
                .map_err(rule_state(k, "replay"))?;
                if settled && to == r.end_ts && out.value != r.end_value {
                    m.problems.push(format!(
                        "combo round {k}: off-chain replay {} differs from on-chain end_value {}",
                        out.value, r.end_value
                    ));
                }
            }
            if let Some((t, v)) = points.last().copied() {
                let ret = round_return(INDEX_ONE, v).map_err(|e| {
                    KeeperError::State(format!("combo round {k}: round_return: {e:?}"))
                })?;
                live = Some((t, ret));
            }
            m.history.extend(points.into_iter().map(|(t, v)| (*k, t, v)));
        }
        m.rounds.push(ComboRoundRow {
            address: *k,
            members: r.members().to_vec(),
            universe_epoch: r.universe_epoch,
            opener: r.opener,
            start_ts: r.start_ts,
            end_ts: r.end_ts,
            status: status_db(r.status),
            back_total: r.back_total,
            fade_total: r.fade_total,
            matched_total: r.matched_total,
            refund_only: r.refund_only,
            end_value: (settled && !r.refund_only).then_some(r.end_value),
            final_return: settled.then_some(r.final_return),
            live,
        });
    }
    m.rounds
        .sort_by_key(|r| (r.start_ts, r.address.to_bytes()));
    for (k, p) in positions {
        let Some(r) = by_key.get(&p.round) else {
            m.problems
                .push(format!("combo position {k}: round {} not found", p.round));
            continue;
        };
        let matched = match r.status {
            RoundStatus::Open => None,
            _ if r.refund_only => Some(0),
            _ => Some(matched_amount(p.offset, p.amount, r.matched_total)),
        };
        let payout = if r.status == RoundStatus::Settled {
            Some(rules::combo_claim_amount(r, p).map_err(rule_state(k, "combo_claim_amount"))?)
        } else {
            None
        };
        m.positions.push(ComboPositionRow {
            address: *k,
            owner: p.owner,
            round: p.round,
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
    m.positions
        .sort_by_key(|p| (p.round.to_bytes(), p.address.to_bytes()));
    Ok(m)
}
