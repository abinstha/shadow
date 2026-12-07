//! The poll loop: read chain state, claim settled positions, plan and send deposits.
//!
//! Failure rules (review finding HB-2):
//! - A failed poll (an RPC read that failed after its retries) is logged at
//!   ERROR and the next poll runs. Only `MAX_CONSECUTIVE_TICK_FAILURES` failed
//!   polls in a row stop the process.
//! - A failed deposit send (for example `DepositClosed`, or an RPC timeout) is
//!   logged and retried at the next poll, on the same side only. After
//!   `MAX_ROUND_ATTEMPTS` failures the round is skipped with an ERROR line.
//! - A failed claim is retried at the next poll. After `MAX_CLAIM_ATTEMPTS`
//!   failures the position is skipped with an ERROR line until a restart.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use solana_signer::Signer;

use shadow_client::{Pubkey, Side, USDC_ONE};

use crate::chain::{self, Chain, ChainError, HousePosition, RpcChain};
use crate::config::Config;
use crate::decide::{
    check_window, claim_allowed, exposure_with_pending, open_exposure, plan_tick, should_claim, Attempt, Caps,
    Decision, Held, HouseState, RoundKind, RoundView, Skip, MAX_CLAIM_ATTEMPTS, MAX_ROUND_ATTEMPTS,
    WINDOW_CLOSE_SECS, WINDOW_OPEN_SECS,
};

/// Failed polls in a row before the process stops (10 min at the default 15 s poll).
pub const MAX_CONSECUTIVE_TICK_FAILURES: u32 = 40;

#[derive(Debug, thiserror::Error)]
pub enum BotError {
    #[error(transparent)]
    Chain(#[from] ChainError),
    #[error(transparent)]
    Client(#[from] shadow_client::ClientError),
    #[error("{count} polls failed in a row; last error: {last}")]
    TickFailures { count: u32, last: String },
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = core::result::Result<T, BotError>;

/// Whole USDC with 6 decimals, for logs.
pub fn usdc(base: u64) -> String {
    format!("{}.{:06}", base / USDC_ONE, base % USDC_ONE)
}

pub struct Bot<C: Chain> {
    chain: C,
    caps: Caps,
    /// HOUSE_INDEX_ROUNDS=1: also match index rounds.
    index_rounds: bool,
    poll: Duration,
    sleep: fn(Duration),
    /// Deposit sends of this process, by round. Dropped when the round leaves Open.
    sent: HashMap<Pubkey, Attempt>,
    /// Failed claims, by position account. Dropped when the position is claimed.
    claim_failures: HashMap<Pubkey, u32>,
}

enum DepositOutcome {
    Sent(String),
    OnChain(Side),
    WindowClosed(i64),
}

enum ClaimOutcome {
    Sent(String),
    AlreadyClaimed,
}

impl Bot<RpcChain> {
    /// Loads the key and checks RPC, Config, the index (when index rounds are on)
    /// and the house token account. Any failure is returned (the binary exits non-zero).
    pub fn start(cfg: Config) -> Result<Self> {
        let house = shadow_client::rpc::load_keypair(&cfg.keypair_path)?;
        let house_pk = house.pubkey();
        let rpc = shadow_client::rpc::client(&cfg.rpc_url);
        let chain = RpcChain::new(rpc, house, cfg.index_rounds.then_some(cfg.index_id));
        tracing::info!(
            "house-bot start: house={house_pk} ata={} rpc={} ({}) combo_rounds=on index_rounds={} \
             max_per_round={} max_total_open={} poll={}s window=[{WINDOW_CLOSE_SECS}s, {WINDOW_OPEN_SECS}s] before start \
             max_round_attempts={MAX_ROUND_ATTEMPTS} max_claim_attempts={MAX_CLAIM_ATTEMPTS} \
             max_failed_polls_in_a_row={MAX_CONSECUTIVE_TICK_FAILURES}",
            chain.house_ata,
            cfg.rpc_url,
            if cfg.rpc_from_env { "SOLANA_DEVNET_RPC" } else { "default; SOLANA_DEVNET_RPC unset" },
            match chain.index {
                Some(index) => format!("on (index_id={} index={index})", cfg.index_id),
                None => "off (HOUSE_INDEX_ROUNDS is not 1)".into(),
            },
            usdc(cfg.caps.per_round),
            usdc(cfg.caps.total_open),
            cfg.poll_secs,
        );
        let config = chain::read_config(&chain.rpc)?;
        if let Some(index) = chain.index {
            let idx = chain::read_index(&chain.rpc, &index)?;
            if idx.id != cfg.index_id {
                return Err(BotError::Invalid(format!("index account {index} has id {}, want {}", idx.id, cfg.index_id)));
            }
        }
        let balance = chain::token_balance(&chain.rpc, &chain.house_ata)?;
        let lamports = chain::sol_balance(&chain.rpc, &house_pk)?;
        let now = chain::chain_now(&chain.rpc)?;
        tracing::info!(
            "house-bot ready: paused={} usdc={} sol_lamports={lamports} chain_now={now} local_minus_chain={}",
            config.paused,
            usdc(balance),
            match local_unix() {
                Some(t) => format!("{}s", t - now),
                None => "unknown (local clock before 1970)".into(),
            },
        );
        Ok(Self::new(chain, cfg.caps, cfg.index_rounds, Duration::from_secs(cfg.poll_secs), std::thread::sleep))
    }
}

impl<C: Chain> Bot<C> {
    pub fn new(chain: C, caps: Caps, index_rounds: bool, poll: Duration, sleep: fn(Duration)) -> Self {
        Self { chain, caps, index_rounds, poll, sleep, sent: HashMap::new(), claim_failures: HashMap::new() }
    }

    pub fn chain(&self) -> &C {
        &self.chain
    }

    /// Polls forever. Returns only after `MAX_CONSECUTIVE_TICK_FAILURES` failed polls in a row.
    pub fn run(&mut self) -> Result<()> {
        self.run_for(None)
    }

    /// Polls `max_polls` times (`None`: forever), sleeping `poll` between polls.
    pub fn run_for(&mut self, max_polls: Option<u64>) -> Result<()> {
        let mut polls: u64 = 0;
        let mut failed_in_a_row: u32 = 0;
        loop {
            match self.tick() {
                Ok(()) => failed_in_a_row = 0,
                Err(e) => {
                    failed_in_a_row += 1;
                    if failed_in_a_row >= MAX_CONSECUTIVE_TICK_FAILURES {
                        tracing::error!(
                            "poll failed ({failed_in_a_row}/{MAX_CONSECUTIVE_TICK_FAILURES} in a row): {e}; stopping"
                        );
                        return Err(BotError::TickFailures { count: failed_in_a_row, last: e.to_string() });
                    }
                    tracing::error!(
                        "poll failed ({failed_in_a_row}/{MAX_CONSECUTIVE_TICK_FAILURES} in a row): {e}; \
                         next poll in {}s",
                        self.poll.as_secs()
                    );
                }
            }
            polls += 1;
            if max_polls.is_some_and(|m| polls >= m) {
                return Ok(());
            }
            (self.sleep)(self.poll);
        }
    }

    /// One poll. Returns an error only when a read every decision needs failed
    /// (clock, Config, house positions, USDC balance, round lists).
    pub fn tick(&mut self) -> Result<()> {
        let now = self.chain.now()?;
        let paused = self.chain.paused()?;
        let positions = self.chain.house_positions()?;
        let exposure = open_exposure(positions.iter().map(|p| (p.amount, p.claimed)))
            .ok_or_else(|| BotError::Invalid("open exposure overflows u64".into()))?;
        let balance = self.chain.usdc_balance()?;
        let mut rounds = self.chain.open_combo_rounds()?;
        let combos = rounds.len();
        if self.index_rounds {
            rounds.extend(self.chain.index_rounds()?);
        }
        let open = rounds.iter().filter(|r| r.open).count();
        tracing::info!(
            "tick chain_now={now} paused={paused} usdc={} open_exposure={} positions={} open_combo_rounds={combos} \
             index_rounds_in_slots={} open={open}",
            usdc(balance),
            usdc(exposure),
            positions.len(),
            rounds.len() - combos,
        );

        // Claims first. Deposits below use the pre-claim exposure and balance:
        // both are conservative (claims only lower exposure and raise balance).
        self.claim_settled(&positions);

        let mut held: HashMap<Pubkey, Held> = HashMap::new();
        for p in &positions {
            let h = held.entry(p.round).or_default();
            match p.side {
                Side::Back => h.back = true,
                Side::Fade => h.fade = true,
            }
        }
        let open_keys: HashSet<Pubkey> = rounds.iter().filter(|r| r.open).map(|r| r.key).collect();
        self.sent.retain(|k, _| open_keys.contains(k));
        let house = HouseState { held, sent: self.sent.clone(), open_exposure: exposure, usdc_balance: balance, paused };
        let pending = exposure_with_pending(&house).saturating_sub(exposure);
        if pending > 0 {
            tracing::info!("pending deposits not yet visible on chain count against the caps: {}", usdc(pending));
        }
        for (r, d) in plan_tick(&rounds, &house, self.caps, now) {
            let base = format!(
                "round={} kind={} start_ts={} secs_left={} back={} fade={}",
                r.key,
                r.kind.as_str(),
                r.start_ts,
                r.start_ts.saturating_sub(now),
                usdc(r.back_total),
                usdc(r.fade_total)
            );
            match d {
                Decision::Skip(why) => tracing::info!("decision {base} skip={}", skip_text(why)),
                Decision::Deposit { side, amount, gap, bound } => {
                    tracing::info!(
                        "decision {base} deposit side={side:?} amount={} gap={} bound={bound:?}",
                        usdc(amount),
                        usdc(gap)
                    );
                    self.deposit(&r, side, amount);
                }
            }
        }
        Ok(())
    }

    /// One deposit send for this poll. Re-reads the house's two position PDAs
    /// (an earlier send may have landed) and the chain clock (window) first.
    /// Never fails the poll: a failure is counted for this round and logged.
    fn deposit(&mut self, r: &RoundView, side: Side, amount: u64) {
        let what = format!("deposit round={} kind={} side={side:?} amount={}", r.key, r.kind.as_str(), usdc(amount));
        if let Some(a) = self.sent.get(&r.key) {
            if a.side != side {
                // decide() returns CommittedOtherSide before this; reaching here is a bug.
                tracing::error!("{what} refused: an earlier send in this round used {:?}", a.side);
                return;
            }
        }
        let res = self.try_deposit(r, side, amount);
        let a = self.sent.entry(r.key).or_insert(Attempt { side, amount, landed: false, failures: 0 });
        a.amount = a.amount.max(amount);
        match res {
            Ok(DepositOutcome::Sent(sig)) => {
                a.landed = true;
                tracing::info!(
                    "deposited round={} kind={} side={side:?} amount={} signature={sig}",
                    r.key,
                    r.kind.as_str(),
                    usdc(amount)
                );
            }
            Ok(DepositOutcome::OnChain(found)) => {
                a.landed = true;
                tracing::warn!("{what}: house position {found:?} already on chain; not sending");
            }
            Ok(DepositOutcome::WindowClosed(secs_left)) => {
                if a.failures > 0 {
                    tracing::error!(
                        "{what} not sent: window closed (secs_left={secs_left}) after {} failed attempts",
                        a.failures
                    );
                } else {
                    tracing::warn!("{what} not sent: window closed, secs_left={secs_left}");
                }
            }
            Err(e) => {
                a.failures += 1;
                let n = a.failures;
                if n >= MAX_ROUND_ATTEMPTS {
                    tracing::error!(
                        "{what} failed (attempt {n}/{MAX_ROUND_ATTEMPTS}): {e}; skipping this round"
                    );
                } else {
                    tracing::warn!(
                        "{what} failed (attempt {n}/{MAX_ROUND_ATTEMPTS}): {e}; retrying next poll, same side only"
                    );
                }
            }
        }
    }

    fn try_deposit(&self, r: &RoundView, side: Side, amount: u64) -> chain::Result<DepositOutcome> {
        if let Some(found) = self.chain.held_side(&r.key, r.kind)? {
            return Ok(DepositOutcome::OnChain(found));
        }
        let now = self.chain.now()?;
        if let Err(Skip::TooLate { secs_left } | Skip::TooEarly { secs_left }) =
            check_window(r.start_ts.saturating_sub(now))
        {
            return Ok(DepositOutcome::WindowClosed(secs_left));
        }
        self.chain.send_deposit(r, side, amount).map(DepositOutcome::Sent)
    }

    /// Claims every unclaimed house position whose round is Settled (both kinds).
    /// Never fails the poll: each failure is counted per position and logged.
    fn claim_settled(&mut self, positions: &[HousePosition]) {
        let unclaimed: Vec<&HousePosition> = positions.iter().filter(|p| !p.claimed).collect();
        let keys: HashSet<Pubkey> = unclaimed.iter().map(|p| p.key).collect();
        self.claim_failures.retain(|k, _| keys.contains(k));
        let todo: Vec<&HousePosition> = unclaimed
            .into_iter()
            .filter(|p| claim_allowed(self.claim_failures.get(&p.key).copied().unwrap_or(0)))
            .collect();
        if todo.is_empty() {
            return;
        }
        let mut rounds: Vec<(Pubkey, RoundKind)> = todo.iter().map(|p| (p.round, p.kind)).collect();
        rounds.sort_by_key(|(k, _)| *k);
        rounds.dedup_by_key(|(k, _)| *k);
        let outcomes = match self.chain.round_outcomes(&rounds) {
            Ok(o) => o,
            Err(e) => {
                for p in &todo {
                    self.claim_failed(p, &format!("read rounds: {e}"));
                }
                return;
            }
        };
        for p in todo {
            let Some(o) = outcomes.get(&p.round).copied() else {
                self.claim_failed(p, "round not returned by the round read");
                continue;
            };
            if !should_claim(p.claimed, o.settled) {
                continue;
            }
            match self.try_claim(p) {
                Ok(ClaimOutcome::Sent(sig)) => tracing::info!(
                    "claimed round={} kind={} side={:?} amount={} refund_only={} final_return_1e9={} signature={sig}",
                    p.round,
                    p.kind.as_str(),
                    p.side,
                    usdc(p.amount),
                    o.refund_only,
                    o.final_return
                ),
                Ok(ClaimOutcome::AlreadyClaimed) => tracing::warn!(
                    "claim round={} kind={} side={:?}: already claimed on chain",
                    p.round,
                    p.kind.as_str(),
                    p.side
                ),
                Err(e) => self.claim_failed(p, &e.to_string()),
            }
        }
    }

    fn try_claim(&self, p: &HousePosition) -> chain::Result<ClaimOutcome> {
        if self.chain.position_claimed(p)? {
            return Ok(ClaimOutcome::AlreadyClaimed);
        }
        self.chain.send_claim(p).map(ClaimOutcome::Sent)
    }

    fn claim_failed(&mut self, p: &HousePosition, detail: &str) {
        let n = self.claim_failures.entry(p.key).or_insert(0);
        *n += 1;
        if claim_allowed(*n) {
            tracing::warn!(
                "claim round={} kind={} side={:?} position={} failed (attempt {n}/{MAX_CLAIM_ATTEMPTS}): {detail}; \
                 retrying next poll",
                p.round,
                p.kind.as_str(),
                p.side,
                p.key
            );
        } else {
            tracing::error!(
                "claim round={} kind={} side={:?} position={} failed (attempt {n}/{MAX_CLAIM_ATTEMPTS}): {detail}; \
                 skipping this position until restart",
                p.round,
                p.kind.as_str(),
                p.side,
                p.key
            );
        }
    }
}

fn skip_text(s: Skip) -> String {
    match s {
        Skip::NotOpen => "not_open".into(),
        Skip::HasPosition { side } => format!("house_holds_{side:?}"),
        Skip::AlreadySent { side } => format!("already_sent_{side:?}"),
        Skip::GaveUp { side, failures } => format!("gave_up(side={side:?}, failures={failures})"),
        Skip::CommittedOtherSide { committed } => format!("committed_other_side({committed:?})"),
        Skip::TooEarly { secs_left } => format!("too_early(secs_left={secs_left})"),
        Skip::TooLate { secs_left } => format!("too_late(secs_left={secs_left})"),
        Skip::Paused => "paused".into(),
        Skip::Balanced => "balanced".into(),
        Skip::TotalCapReached { open_exposure, cap } => {
            format!("total_cap_reached(open={}, cap={})", usdc(open_exposure), usdc(cap))
        }
        Skip::NoBalance => "no_usdc_balance".into(),
    }
}

/// Local Unix time, only to log the skew against the chain clock. Decisions use chain time.
fn local_unix() -> Option<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use super::*;
    use crate::chain::RoundOutcome;

    const U: u64 = USDC_ONE;
    const NOW: i64 = 1_000_000;
    const CAPS: Caps = Caps { per_round: 100 * U, total_open: 1_000 * U };

    /// In-memory chain. Sends that succeed create the position, like the program.
    #[derive(Default)]
    struct Fake {
        now: Cell<i64>,
        /// Upcoming `now()` calls that fail.
        fail_now: Cell<u32>,
        positions: RefCell<Vec<HousePosition>>,
        balance: Cell<u64>,
        combos: RefCell<Vec<RoundView>>,
        index: RefCell<Vec<RoundView>>,
        index_calls: Cell<u32>,
        outcomes: RefCell<HashMap<Pubkey, RoundOutcome>>,
        /// Scripted deposit errors per round (front first); empty: success.
        deposit_errors: RefCell<HashMap<Pubkey, VecDeque<String>>>,
        /// Every deposit send: (round, side, amount, ok).
        deposits: RefCell<Vec<(Pubkey, Side, u64, bool)>>,
        claim_errors: RefCell<HashMap<Pubkey, VecDeque<String>>>,
        /// Every claim send: (position, ok).
        claims: RefCell<Vec<(Pubkey, bool)>>,
    }

    fn rpc_err(op: &'static str) -> ChainError {
        ChainError::Rpc { op, detail: "connection reset".into() }
    }

    impl Chain for Fake {
        fn now(&self) -> chain::Result<i64> {
            if self.fail_now.get() > 0 {
                self.fail_now.set(self.fail_now.get() - 1);
                return Err(rpc_err("get clock sysvar"));
            }
            Ok(self.now.get())
        }
        fn paused(&self) -> chain::Result<bool> {
            Ok(false)
        }
        fn house_positions(&self) -> chain::Result<Vec<HousePosition>> {
            Ok(self.positions.borrow().clone())
        }
        fn usdc_balance(&self) -> chain::Result<u64> {
            Ok(self.balance.get())
        }
        fn index_rounds(&self) -> chain::Result<Vec<RoundView>> {
            self.index_calls.set(self.index_calls.get() + 1);
            Ok(self.index.borrow().clone())
        }
        fn open_combo_rounds(&self) -> chain::Result<Vec<RoundView>> {
            Ok(self.combos.borrow().iter().filter(|r| r.open).copied().collect())
        }
        fn round_outcomes(&self, rounds: &[(Pubkey, RoundKind)]) -> chain::Result<HashMap<Pubkey, RoundOutcome>> {
            let o = self.outcomes.borrow();
            rounds
                .iter()
                .map(|(k, _)| o.get(k).map(|v| (*k, *v)).ok_or_else(|| ChainError::Invalid(format!("missing {k}"))))
                .collect()
        }
        fn held_side(&self, round: &Pubkey, _kind: RoundKind) -> chain::Result<Option<Side>> {
            Ok(self.positions.borrow().iter().find(|p| p.round == *round).map(|p| p.side))
        }
        fn position_claimed(&self, position: &HousePosition) -> chain::Result<bool> {
            Ok(self.positions.borrow().iter().any(|p| p.key == position.key && p.claimed))
        }
        fn send_deposit(&self, round: &RoundView, side: Side, amount: u64) -> chain::Result<String> {
            let err = self.deposit_errors.borrow_mut().get_mut(&round.key).and_then(|q| q.pop_front());
            self.deposits.borrow_mut().push((round.key, side, amount, err.is_none()));
            if let Some(e) = err {
                return Err(ChainError::Send(e));
            }
            self.positions.borrow_mut().push(HousePosition {
                key: Pubkey::new_unique(),
                kind: round.kind,
                round: round.key,
                side,
                amount,
                claimed: false,
            });
            // The round exists on chain (not settled yet), as for a real deposit.
            self.outcomes
                .borrow_mut()
                .entry(round.key)
                .or_insert(RoundOutcome { settled: false, refund_only: false, final_return: 0 });
            Ok("sig".into())
        }
        fn send_claim(&self, position: &HousePosition) -> chain::Result<String> {
            let err = self.claim_errors.borrow_mut().get_mut(&position.key).and_then(|q| q.pop_front());
            self.claims.borrow_mut().push((position.key, err.is_none()));
            if let Some(e) = err {
                return Err(ChainError::Send(e));
            }
            for p in self.positions.borrow_mut().iter_mut().filter(|p| p.key == position.key) {
                p.claimed = true;
            }
            Ok("sig".into())
        }
    }

    fn fake() -> Fake {
        let f = Fake::default();
        f.now.set(NOW);
        f.balance.set(10_000 * U);
        f
    }

    fn view(kind: RoundKind, secs_left: i64, back: u64, fade: u64) -> RoundView {
        RoundView { key: Pubkey::new_unique(), kind, start_ts: NOW + secs_left, open: true, back_total: back, fade_total: fade }
    }

    fn bot(f: Fake, index_rounds: bool) -> Bot<Fake> {
        Bot::new(f, CAPS, index_rounds, Duration::from_secs(15), |_| {})
    }

    fn sends(b: &Bot<Fake>, round: &Pubkey) -> Vec<(Side, u64, bool)> {
        b.chain().deposits.borrow().iter().filter(|d| d.0 == *round).map(|d| (d.1, d.2, d.3)).collect()
    }

    const DEPOSIT_CLOSED: &str =
        "RPC response error -32002: Transaction simulation failed: Error processing Instruction 0: custom program error: DepositClosed";

    // ---- HB-2: one failure must not end the process

    #[test]
    fn late_deposit_does_not_stop_the_bot_and_other_rounds_still_get_matched() {
        let f = fake();
        let late = view(RoundKind::Combo, 20, 50 * U, 0);
        let other = view(RoundKind::Combo, 30, 0, 40 * U);
        f.combos.borrow_mut().extend([late, other]);
        f.deposit_errors.borrow_mut().insert(late.key, VecDeque::from([DEPOSIT_CLOSED.to_string()]));
        let mut b = bot(f, false);
        assert!(b.run_for(Some(1)).is_ok(), "a DepositClosed error must not end the run");
        assert_eq!(sends(&b, &other.key), vec![(Side::Back, 40 * U, true)]);
        assert_eq!(sends(&b, &late.key), vec![(Side::Fade, 50 * U, false)]);
    }

    #[test]
    fn one_failed_rpc_poll_does_not_stop_the_bot() {
        let f = fake();
        let r = view(RoundKind::Combo, 30, 50 * U, 0);
        f.combos.borrow_mut().push(r);
        f.fail_now.set(1);
        let mut b = bot(f, false);
        assert!(b.run_for(Some(2)).is_ok(), "one failed poll must not end the run");
        assert_eq!(sends(&b, &r.key), vec![(Side::Fade, 50 * U, true)]);
    }

    #[test]
    fn a_failing_round_is_retried_next_poll_then_skipped_after_the_bound() {
        let f = fake();
        let r = view(RoundKind::Combo, 30, 50 * U, 0);
        f.combos.borrow_mut().push(r);
        f.deposit_errors
            .borrow_mut()
            .insert(r.key, (0..10).map(|_| "blockhash not found".to_string()).collect());
        let mut b = bot(f, false);
        assert!(b.run_for(Some(6)).is_ok());
        // One send per poll, MAX_ROUND_ATTEMPTS in total, then the round is skipped.
        let got = sends(&b, &r.key);
        assert_eq!(got.len(), MAX_ROUND_ATTEMPTS as usize);
        assert!(got.iter().all(|s| *s == (Side::Fade, 50 * U, false)));
    }

    #[test]
    fn a_failed_send_never_turns_into_the_other_side() {
        let f = fake();
        let r = view(RoundKind::Combo, 30, 50 * U, 0);
        f.combos.borrow_mut().push(r);
        f.deposit_errors.borrow_mut().insert(r.key, VecDeque::from(["timeout".to_string()]));
        let mut b = bot(f, false);
        assert!(b.run_for(Some(1)).is_ok());
        // A user adds Fade: Back is now the smaller side. The failed Fade send may
        // still land, so the house must not deposit Back.
        b.chain().combos.borrow_mut()[0].fade_total = 80 * U;
        assert!(b.run_for(Some(3)).is_ok());
        assert_eq!(sends(&b, &r.key), vec![(Side::Fade, 50 * U, false)]);
    }

    #[test]
    fn failed_polls_are_bounded_and_a_good_poll_resets_the_count() {
        let f = fake();
        f.fail_now.set(MAX_CONSECUTIVE_TICK_FAILURES - 1);
        let mut b = bot(f, false);
        assert!(b.run_for(Some(u64::from(MAX_CONSECUTIVE_TICK_FAILURES))).is_ok());
        b.chain().fail_now.set(u32::MAX);
        match b.run_for(None) {
            Err(BotError::TickFailures { count, .. }) => assert_eq!(count, MAX_CONSECUTIVE_TICK_FAILURES),
            other => panic!("expected TickFailures, got {other:?}"),
        }
    }

    // ---- combos and index rounds

    #[test]
    fn matches_every_open_combo_round_and_ignores_index_rounds_by_default() {
        let f = fake();
        let a = view(RoundKind::Combo, 20, 30 * U, 0);
        let c = view(RoundKind::Combo, 40, 0, 250 * U);
        let mut live = view(RoundKind::Combo, 30, 70 * U, 0);
        live.open = false;
        let idx = view(RoundKind::Index, 30, 10 * U, 0);
        f.combos.borrow_mut().extend([a, c, live]);
        f.index.borrow_mut().push(idx);
        let mut b = bot(f, false);
        assert!(b.run_for(Some(2)).is_ok());
        assert_eq!(sends(&b, &a.key), vec![(Side::Fade, 30 * U, true)]);
        assert_eq!(sends(&b, &c.key), vec![(Side::Back, 100 * U, true)]);
        assert!(sends(&b, &live.key).is_empty());
        assert!(sends(&b, &idx.key).is_empty());
        assert_eq!(b.chain().index_calls.get(), 0);
    }

    #[test]
    fn index_rounds_are_matched_when_enabled() {
        let f = fake();
        let idx = view(RoundKind::Index, 30, 10 * U, 0);
        f.index.borrow_mut().push(idx);
        let mut b = bot(f, true);
        assert!(b.run_for(Some(1)).is_ok());
        assert_eq!(sends(&b, &idx.key), vec![(Side::Fade, 10 * U, true)]);
    }

    #[test]
    fn total_cap_counts_open_positions_of_both_kinds() {
        let f = fake();
        for (kind, amount) in [(RoundKind::Index, 500 * U), (RoundKind::Combo, 450 * U)] {
            f.positions.borrow_mut().push(HousePosition {
                key: Pubkey::new_unique(),
                kind,
                round: Pubkey::new_unique(),
                side: Side::Back,
                amount,
                claimed: false,
            });
        }
        for p in f.positions.borrow().iter() {
            f.outcomes.borrow_mut().insert(p.round, RoundOutcome { settled: false, refund_only: false, final_return: 0 });
        }
        let r = view(RoundKind::Combo, 30, 0, 90 * U);
        f.combos.borrow_mut().push(r);
        let mut b = bot(f, false);
        assert!(b.run_for(Some(1)).is_ok());
        assert_eq!(sends(&b, &r.key), vec![(Side::Back, 50 * U, true)]);
    }

    #[test]
    fn claims_settled_combo_positions_only() {
        let f = fake();
        let mk = |kind, claimed| HousePosition {
            key: Pubkey::new_unique(),
            kind,
            round: Pubkey::new_unique(),
            side: Side::Fade,
            amount: 5 * U,
            claimed,
        };
        let settled = mk(RoundKind::Combo, false);
        let live = mk(RoundKind::Combo, false);
        let done = mk(RoundKind::Combo, true);
        let refund = mk(RoundKind::Index, false);
        f.positions.borrow_mut().extend([settled, live, done, refund]);
        let mut o = f.outcomes.borrow_mut();
        o.insert(settled.round, RoundOutcome { settled: true, refund_only: false, final_return: 12 });
        o.insert(live.round, RoundOutcome { settled: false, refund_only: false, final_return: 0 });
        o.insert(done.round, RoundOutcome { settled: true, refund_only: false, final_return: 0 });
        o.insert(refund.round, RoundOutcome { settled: true, refund_only: true, final_return: 0 });
        drop(o);
        let mut b = bot(f, false);
        assert!(b.run_for(Some(2)).is_ok());
        let claims = b.chain().claims.borrow().clone();
        // Settled combo and settled (refund-only) index position, once each.
        assert_eq!(claims.len(), 2);
        assert!(claims.contains(&(settled.key, true)));
        assert!(claims.contains(&(refund.key, true)));
    }

    #[test]
    fn a_failing_claim_is_bounded_and_does_not_stop_deposits() {
        let f = fake();
        let p = HousePosition {
            key: Pubkey::new_unique(),
            kind: RoundKind::Combo,
            round: Pubkey::new_unique(),
            side: Side::Back,
            amount: 5 * U,
            claimed: false,
        };
        f.positions.borrow_mut().push(p);
        f.outcomes.borrow_mut().insert(p.round, RoundOutcome { settled: true, refund_only: false, final_return: 0 });
        f.claim_errors.borrow_mut().insert(p.key, (0..10).map(|_| "rpc timeout".to_string()).collect());
        let r = view(RoundKind::Combo, 30, 20 * U, 0);
        f.combos.borrow_mut().push(r);
        let mut b = bot(f, false);
        assert!(b.run_for(Some(6)).is_ok());
        assert_eq!(b.chain().claims.borrow().len(), MAX_CLAIM_ATTEMPTS as usize);
        assert_eq!(sends(&b, &r.key), vec![(Side::Fade, 20 * U, true)]);
    }

    #[test]
    fn usdc_formats_base_units() {
        assert_eq!(usdc(0), "0.000000");
        assert_eq!(usdc(200 * USDC_ONE), "200.000000");
        assert_eq!(usdc(1_500_001), "1.500001");
    }
}
