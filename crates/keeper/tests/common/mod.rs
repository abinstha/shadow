//! Fakes shared by the `--submit` tests: clock, prices, traders and an
//! in-memory chain. No network.
//!
//! The fake chain runs the program's own rule functions (`shadow::rules` for
//! the index flow, `shadow::combo` for combos) on host copies of the accounts,
//! the same functions the deployed handlers call.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use keeper::chain::{Chain, Tx, TxError};
use keeper::engine::RoundTiming;
use keeper::{Clock, KeeperError, TraderSource};
use phoenix_reader::{Position as PxPosition, TraderSnapshot};
use price_feed::{PriceError, PriceSource, Quote};
use shadow::combo::{self, FeedInput};
use shadow::rules::{self, StepInput};
use shadow::state::{
    ComboPosition, ComboRound, Config, Feed, IndexAccount, Position, Round, Side,
};
use solana_pubkey::Pubkey;

/// A 5-minute boundary (1_800_000_000 = 6_000_000 × 300).
pub const T: i64 = 1_800_000_000;
pub const SHORT: RoundTiming = RoundTiming {
    round_secs: 300,
    every_secs: 300,
};

#[derive(Clone)]
pub struct FakeClock(pub Arc<AtomicI64>);

impl Clock for FakeClock {
    fn now(&self) -> Result<i64, KeeperError> {
        Ok(self.0.load(Ordering::SeqCst))
    }
    async fn sleep_until(&self, ts: i64) {
        self.0.fetch_max(ts + 1, Ordering::SeqCst);
    }
}

pub struct FakePrices(pub Arc<AtomicI64>);

/// SOL alternates +1%/−1%, BTC +0.5% per step, ETH flat.
pub fn prices_at(step: i64) -> [u64; 3] {
    let k = (step / 60).rem_euclid(2) as u64;
    let n = ((step - T) / 60).max(0) as u64;
    [
        5_000_000_000 + k * 50_000_000,
        4_000_000_000_000 + n * 20_000_000_000,
        200_000_000_000,
    ]
}

impl PriceSource for FakePrices {
    async fn latest(&self) -> Result<[Quote; 3], PriceError> {
        let now = self.0.load(Ordering::SeqCst);
        let step = now - now.rem_euclid(60);
        Ok(prices_at(step).map(|price_1e8| Quote {
            price_1e8,
            publish_time: step,
            source: "fake",
        }))
    }
    fn name(&self) -> &'static str {
        "fake"
    }
}

/// Snapshot only: `authorities` keeps the trait's default (an error).
pub struct FakeTraders(pub Vec<TraderSnapshot>);

impl TraderSource for FakeTraders {
    async fn fetch(&self) -> Result<Vec<TraderSnapshot>, KeeperError> {
        Ok(self.0.clone())
    }
}

/// Snapshot plus owners; counts `authorities` calls.
pub struct OwnedTraders {
    pub list: Vec<TraderSnapshot>,
    pub owners: HashMap<Pubkey, Pubkey>,
    pub auth_calls: Arc<AtomicUsize>,
}

impl TraderSource for OwnedTraders {
    async fn fetch(&self) -> Result<Vec<TraderSnapshot>, KeeperError> {
        Ok(self.list.clone())
    }
    async fn authorities(&self, traders: Vec<Pubkey>) -> Result<HashMap<Pubkey, Pubkey>, KeeperError> {
        self.auth_calls.fetch_add(1, Ordering::SeqCst);
        traders
            .iter()
            .map(|t| {
                self.owners
                    .get(t)
                    .map(|o| (*t, *o))
                    .ok_or_else(|| KeeperError::Chain(format!("no owner for {t}")))
            })
            .collect()
    }
}

#[derive(Default)]
pub struct ChainState {
    pub indexes: HashMap<u64, IndexAccount>,
    pub rounds: BTreeMap<(u64, i64), Round>,
    pub positions: Vec<(Pubkey, Position)>,
    pub feed: Option<Box<Feed>>,
    pub combos: BTreeMap<Pubkey, ComboRound>,
    pub combo_positions: Vec<(Pubkey, ComboPosition)>,
    /// (tx, cluster time) of every accepted transaction.
    pub log: Vec<(Tx, i64)>,
}

type FailFn = dyn Fn(&Tx) -> bool + Send + Sync;

pub struct FakeChain {
    pub clock: Arc<AtomicI64>,
    pub config: Config,
    pub keeper: Pubkey,
    pub admin: Option<Pubkey>,
    pub st: Mutex<ChainState>,
    /// Transactions this returns true for are rejected.
    fail: Mutex<Option<Box<FailFn>>>,
    /// Seconds each `send` takes (send and confirm). Advances the shared clock.
    pub send_secs: AtomicI64,
}

pub fn rule_err(tx: &Tx, e: shadow::error::ShadowError) -> TxError {
    TxError::Rejected {
        tx: tx.label(),
        sig: "fake-sig".into(),
        detail: format!("{e:?}"),
    }
}

impl FakeChain {
    pub fn new(clock: Arc<AtomicI64>, admin: bool) -> Self {
        let keeper = Pubkey::new_from_array([201; 32]);
        let admin_key = Pubkey::new_from_array([202; 32]);
        Self {
            clock,
            config: Config {
                admin: admin_key,
                keeper,
                usdc_mint: Pubkey::new_from_array([203; 32]),
                vault: Pubkey::new_from_array([204; 32]),
                paused: false,
                bump: 0,
            },
            keeper,
            admin: admin.then_some(admin_key),
            st: Mutex::new(ChainState::default()),
            fail: Mutex::new(None),
            send_secs: AtomicI64::new(0),
        }
    }

    pub fn set_fail(&self, f: impl Fn(&Tx) -> bool + Send + Sync + 'static) {
        *self.fail.lock().expect("lock") = Some(Box::new(f));
    }

    pub fn deposit(&self, index_id: u64, start_ts: i64, owner: Pubkey, side: Side, amount: u64) {
        let now = self.clock.load(Ordering::SeqCst);
        let mut st = self.st.lock().expect("lock");
        let round = st.rounds.get_mut(&(index_id, start_ts)).expect("round");
        let offset = rules::deposit(round, side, amount, now).expect("deposit");
        let index = shadow_client::index_pda(index_id).0;
        let round_key = shadow_client::round_pda(&index, start_ts).0;
        let key = shadow_client::position_pda(&round_key, &owner, side).0;
        st.positions.push((
            key,
            Position {
                owner,
                round: round_key,
                side,
                amount,
                offset,
                claimed: false,
                bump: 0,
            },
        ));
    }

    /// Admin `init_feed` + `set_universe` (what `shadow-admin set-universe` does).
    pub fn set_universe(&self, traders: &[Pubkey]) {
        let mut st = self.st.lock().expect("lock");
        let feed = st.feed.get_or_insert_with(|| Box::new(Feed::fresh(0)));
        combo::set_universe(&self.config, &self.config.admin, feed, traders).expect("set_universe");
    }

    /// `open_combo_round` sent by another wallet (a user-made combo).
    pub fn open_user_combo(&self, members: &[u8], start_ts: i64, duration_secs: u32, opener: Pubkey) -> Pubkey {
        let now = self.clock.load(Ordering::SeqCst);
        let mut st = self.st.lock().expect("lock");
        let key = shadow_client::combo_round_pda(members, start_ts).0;
        assert!(!st.combos.contains_key(&key), "round exists");
        let feed = st.feed.as_mut().expect("feed");
        let r = combo::open_combo_round(feed, members, start_ts, duration_secs, now, opener, 0)
            .expect("open_combo_round");
        st.combos.insert(key, r);
        key
    }

    pub fn deposit_combo(&self, round: Pubkey, owner: Pubkey, side: Side, amount: u64) -> Pubkey {
        let now = self.clock.load(Ordering::SeqCst);
        let mut st = self.st.lock().expect("lock");
        let r = st.combos.get_mut(&round).expect("combo round");
        let offset = combo::deposit_combo(r, side, amount, now).expect("deposit_combo");
        let key = shadow_client::combo_position_pda(&round, &owner, side).0;
        st.combo_positions.push((
            key,
            ComboPosition {
                owner,
                round,
                side,
                amount,
                offset,
                claimed: false,
                bump: 0,
            },
        ));
        key
    }

    pub fn combo(&self, round: &Pubkey) -> Option<ComboRound> {
        self.st.lock().expect("lock").combos.get(round).cloned()
    }

    pub fn feed_copy(&self) -> Box<Feed> {
        self.st.lock().expect("lock").feed.clone().expect("feed")
    }

    pub fn sent(&self) -> Vec<(Tx, i64)> {
        self.st.lock().expect("lock").log.clone()
    }
}

impl Chain for FakeChain {
    fn now(&self) -> Result<i64, KeeperError> {
        Ok(self.clock.load(Ordering::SeqCst))
    }
    fn keeper_key(&self) -> Pubkey {
        self.keeper
    }
    fn admin_key(&self) -> Option<Pubkey> {
        self.admin
    }
    fn config(&self) -> Result<Option<Config>, KeeperError> {
        Ok(Some(Config { ..self.config }))
    }
    fn index(&self, id: u64) -> Result<Option<IndexAccount>, KeeperError> {
        Ok(self.st.lock().expect("lock").indexes.get(&id).copied())
    }
    fn rounds(&self, index_id: u64) -> Result<Vec<(Pubkey, Round)>, KeeperError> {
        let index = shadow_client::index_pda(index_id).0;
        let st = self.st.lock().expect("lock");
        Ok(st
            .rounds
            .iter()
            .filter(|((i, _), _)| *i == index_id)
            .map(|((_, s), r)| (shadow_client::round_pda(&index, *s).0, r.clone()))
            .collect())
    }
    fn positions(&self) -> Result<Vec<(Pubkey, Position)>, KeeperError> {
        Ok(self.st.lock().expect("lock").positions.clone())
    }
    fn feed(&self) -> Result<Option<Box<Feed>>, KeeperError> {
        Ok(self.st.lock().expect("lock").feed.clone())
    }
    fn combo_rounds(&self) -> Result<Vec<(Pubkey, ComboRound)>, KeeperError> {
        let st = self.st.lock().expect("lock");
        Ok(st.combos.iter().map(|(k, r)| (*k, r.clone())).collect())
    }
    fn combo_positions(&self) -> Result<Vec<(Pubkey, ComboPosition)>, KeeperError> {
        Ok(self.st.lock().expect("lock").combo_positions.clone())
    }
    fn send(&self, tx: &Tx) -> Result<String, TxError> {
        self.clock
            .fetch_add(self.send_secs.load(Ordering::SeqCst), Ordering::SeqCst);
        if let Some(f) = self.fail.lock().expect("lock").as_ref() {
            if f(tx) {
                return Err(TxError::Rejected {
                    tx: tx.label(),
                    sig: "fake-failed-sig".into(),
                    detail: "injected failure".into(),
                });
            }
        }
        let now = self.clock.load(Ordering::SeqCst);
        let mut st = self.st.lock().expect("lock");
        let n = st.log.len();
        match tx {
            Tx::CreateIndex { id, members } => {
                if self.admin.is_none() {
                    return Err(TxError::Setup {
                        tx: tx.label(),
                        detail: "no admin key".into(),
                    });
                }
                if st.indexes.contains_key(id) {
                    return Err(TxError::Rejected {
                        tx: tx.label(),
                        sig: "x".into(),
                        detail: "account in use".into(),
                    });
                }
                let mut ix = IndexAccount::fresh(*id, 0);
                rules::init_index(&mut ix, members).map_err(|e| rule_err(tx, e))?;
                st.indexes.insert(*id, ix);
            }
            Tx::PostStep {
                index_id,
                step_ts,
                weights,
                prices,
                publish_times,
            } => {
                let ix = st.indexes.get_mut(index_id).expect("index");
                rules::post_step(
                    ix,
                    &StepInput {
                        step_ts: *step_ts,
                        observed_weights: *weights,
                        prices: *prices,
                        publish_times: *publish_times,
                    },
                    now,
                )
                .map_err(|e| rule_err(tx, e))?;
            }
            Tx::OpenRound {
                index_id,
                start_ts,
                duration_secs,
            } => {
                if st.rounds.contains_key(&(*index_id, *start_ts)) {
                    return Err(rule_err(tx, shadow::error::ShadowError::RoundExists));
                }
                let ix = st.indexes.get_mut(index_id).expect("index");
                let end = rules::open_round(ix, *start_ts, *duration_secs, now)
                    .map_err(|e| rule_err(tx, e))?;
                let index = shadow_client::index_pda(*index_id).0;
                st.rounds
                    .insert((*index_id, *start_ts), Round::new(index, *start_ts, end, 0));
            }
            Tx::StartRound { index_id, start_ts }
            | Tx::SettleRound { index_id, start_ts }
            | Tx::ExpireRound { index_id, start_ts } => {
                let mut ix = *st.indexes.get(index_id).expect("index");
                let mut round = st
                    .rounds
                    .get(&(*index_id, *start_ts))
                    .cloned()
                    .ok_or_else(|| rule_err(tx, shadow::error::ShadowError::RoundNotRegistered))?;
                let r = match tx {
                    Tx::StartRound { .. } => rules::start_round(&mut ix, &mut round, now),
                    Tx::SettleRound { .. } => rules::settle_round(&mut ix, &mut round),
                    _ => rules::expire_round(&mut ix, &mut round, now),
                };
                r.map_err(|e| rule_err(tx, e))?;
                st.indexes.insert(*index_id, ix);
                st.rounds.insert((*index_id, *start_ts), round);
            }
            Tx::PostFeed {
                step_ts,
                prices,
                publish_times,
                weights,
            } => {
                let feed = st.feed.as_mut().ok_or_else(|| TxError::Rejected {
                    tx: tx.label(),
                    sig: "x".into(),
                    detail: "feed account missing".into(),
                })?;
                combo::post_feed(
                    &self.config,
                    &self.keeper,
                    feed,
                    &FeedInput {
                        step_ts: *step_ts,
                        prices: *prices,
                        publish_times: *publish_times,
                        weights: **weights,
                    },
                    now,
                )
                .map_err(|e| rule_err(tx, e))?;
            }
            Tx::OpenComboRound {
                members,
                start_ts,
                duration_secs,
            } => {
                let key = shadow_client::combo_round_pda(members, *start_ts).0;
                if st.combos.contains_key(&key) {
                    return Err(TxError::Rejected {
                        tx: tx.label(),
                        sig: "x".into(),
                        detail: "account in use".into(),
                    });
                }
                let feed = st.feed.as_mut().expect("feed");
                let r = combo::open_combo_round(
                    feed,
                    members,
                    *start_ts,
                    *duration_secs,
                    now,
                    self.keeper,
                    0,
                )
                .map_err(|e| rule_err(tx, e))?;
                st.combos.insert(key, r);
            }
            Tx::StartComboRound { round }
            | Tx::SettleComboRound { round }
            | Tx::ExpireComboRound { round } => {
                let mut feed = st.feed.clone().expect("feed");
                let mut r = st
                    .combos
                    .get(round)
                    .cloned()
                    .ok_or_else(|| TxError::Rejected {
                        tx: tx.label(),
                        sig: "x".into(),
                        detail: "no combo round".into(),
                    })?;
                let res = match tx {
                    Tx::StartComboRound { .. } => combo::start_combo_round(&mut feed, &mut r, now),
                    Tx::SettleComboRound { .. } => {
                        combo::settle_combo_round(&mut feed, &mut r, now).map(|_| ())
                    }
                    _ => combo::expire_combo_round(&mut feed, &mut r, now),
                };
                res.map_err(|e| rule_err(tx, e))?;
                st.feed = Some(feed);
                st.combos.insert(*round, r);
            }
        }
        st.log.push((tx.clone(), now));
        Ok(format!("sig{n}"))
    }
}

// ---------------------------------------------------------------- data

pub fn pk(i: u8) -> Pubkey {
    Pubkey::new_from_array([i; 32])
}

pub fn owner(i: u8) -> Pubkey {
    Pubkey::new_from_array([100 + i; 32])
}

pub fn pos(symbol: &str, base_lots: i64, bld: i8) -> PxPosition {
    PxPosition {
        asset_id: 0,
        symbol: symbol.to_string(),
        base_lots,
        base_lot_decimals: bld,
        notional_quote_lots: base_lots * 7,
        virtual_quote_lots: 0,
        unrealized_pnl_quote_lots: 0,
        unsettled_funding_quote_lots: 0,
    }
}

pub fn count(store: &keeper::Store, sql: &str) -> i64 {
    store
        .conn()
        .query_row(sql, [], |r| r.get(0))
        .expect("count")
}
