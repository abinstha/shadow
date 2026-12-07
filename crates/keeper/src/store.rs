//! SQLite writes for the read API (`crates/api/schema.sql`).
//!
//! The DB is opened with `api::open_file` / `api::open_memory`, so the keeper
//! uses the API's exact schema and WAL setting. One step is one transaction.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use solana_pubkey::Pubkey;

use crate::combo::{ComboMirror, PresetLabel, UniverseRow};
use crate::engine::{IndexDef, IndexState, RoundStatus, SimRound, StepReport, TraderRow};
use crate::error::KeeperError;
use crate::submit::ChainMirror;

/// Upsert the latest trader rows and append their history at `ts`.
fn write_traders(
    tx: &rusqlite::Transaction<'_>,
    ts: i64,
    traders: &[TraderRow],
    src: &str,
) -> Result<(), KeeperError> {
    for t in traders {
        let pk = t.pubkey.to_string();
        tx.execute(
            "INSERT INTO traders (pubkey, equity, w_sol_bps, w_btc_bps, w_eth_bps, updated_ts, source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(pubkey) DO UPDATE SET equity = excluded.equity, w_sol_bps = excluded.w_sol_bps, \
             w_btc_bps = excluded.w_btc_bps, w_eth_bps = excluded.w_eth_bps, \
             updated_ts = excluded.updated_ts, source = excluded.source",
            params![pk, t.equity, t.weights[0], t.weights[1], t.weights[2], ts, src],
        )
        .map_err(KeeperError::db(format!("upsert trader {pk}")))?;
        tx.execute("DELETE FROM trader_positions WHERE trader = ?1", [&pk])
            .map_err(KeeperError::db(format!("clear positions {pk}")))?;
        for p in &t.positions {
            tx.execute(
                "INSERT INTO trader_positions (trader, asset, base_size, notional, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![pk, p.asset, p.base_size_1e8, p.notional, src],
            )
            .map_err(KeeperError::db(format!("insert position {pk} {}", p.asset)))?;
        }
        tx.execute(
            "INSERT INTO trader_history (trader, ts, equity, w_sol_bps, w_btc_bps, w_eth_bps, source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![pk, ts, t.equity, t.weights[0], t.weights[1], t.weights[2], src],
        )
        .map_err(KeeperError::db(format!("insert trader history {pk} at {ts}")))?;
    }
    Ok(())
}

pub struct Store {
    conn: Connection,
    /// Value of the `source` column for every row this keeper writes.
    source: &'static str,
}

fn to_i64(v: u64, what: &str) -> Result<i64, KeeperError> {
    i64::try_from(v)
        .map_err(|_| KeeperError::State(format!("{what} {v} does not fit SQLite INTEGER")))
}

fn to_u64(v: i64, what: &str) -> Result<u64, KeeperError> {
    u64::try_from(v).map_err(|_| KeeperError::DbContents(format!("{what} is negative: {v}")))
}

impl Store {
    pub fn open_file(path: &Path, source: &'static str) -> Result<Self, KeeperError> {
        let conn = api::open_file(path).map_err(KeeperError::Config)?;
        Ok(Self { conn, source })
    }

    pub fn open_memory(source: &'static str) -> Result<Self, KeeperError> {
        let conn = api::open_memory().map_err(KeeperError::Config)?;
        Ok(Self { conn, source })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn source(&self) -> &'static str {
        self.source
    }

    /// Refuse to mix our rows with rows from another writer (demo seed or the
    /// other keeper mode) under the same index id.
    pub fn check_ownership(&self, defs: &[IndexDef]) -> Result<(), KeeperError> {
        let ids: Vec<&str> = defs.iter().map(|d| d.id).collect();
        self.check_ownership_ids(&ids)
    }

    /// [`Store::check_ownership`] by `indexes.id`.
    pub fn check_ownership_ids(&self, ids: &[&str]) -> Result<(), KeeperError> {
        for id in ids {
            let other: Option<String> = self
                .conn
                .query_row("SELECT source FROM indexes WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(KeeperError::db(format!("read indexes row {id}")))?;
            if let Some(src) = other {
                if src != self.source {
                    return Err(KeeperError::DbContents(format!(
                        "index {id} was written by source {src:?}, this keeper writes {:?}. \
                         Remove the other rows first, e.g. DELETE FROM indexes WHERE source = '{src}';",
                        self.source
                    )));
                }
            }
        }
        Ok(())
    }

    /// Load the state to resume for one index, or a fresh index when it has no row.
    pub fn load_index(&self, def: IndexDef, id: u64) -> Result<IndexState, KeeperError> {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT value, last_step_ts FROM indexes WHERE id = ?1 AND source = ?2",
                params![def.id, self.source],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(KeeperError::db(format!("read index {}", def.id)))?;
        let Some((value, last_step_ts)) = row else {
            return Ok(IndexState::fresh(def, id));
        };
        let value = to_u64(value, "indexes.value")?;

        let mut stmt = self
            .conn
            .prepare("SELECT trader FROM index_members WHERE index_id = ?1 ORDER BY slot")
            .map_err(KeeperError::db("prepare members"))?;
        let members = stmt
            .query_map([def.id], |r| r.get::<_, String>(0))
            .map_err(KeeperError::db("read members"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(KeeperError::db("read members"))?;
        let members = members
            .iter()
            .map(|s| {
                s.parse::<Pubkey>().map_err(|e| {
                    KeeperError::DbContents(format!("index_members.trader {s:?}: {e}"))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let mut stmt = self
            .conn
            .prepare(
                "SELECT start_ts, end_ts, status, start_value FROM rounds \
                 WHERE index_id = ?1 AND status IN ('open', 'live') ORDER BY start_ts",
            )
            .map_err(KeeperError::db("prepare rounds"))?;
        let raw = stmt
            .query_map([def.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })
            .map_err(KeeperError::db("read rounds"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(KeeperError::db("read rounds"))?;
        let mut rounds = Vec::with_capacity(raw.len());
        for (start_ts, end_ts, status, start_value) in raw {
            let status = match status.as_str() {
                "open" => RoundStatus::Open,
                "live" => RoundStatus::Live,
                other => return Err(KeeperError::DbContents(format!("rounds.status {other:?}"))),
            };
            rounds.push(SimRound {
                start_ts,
                end_ts,
                status,
                start_value: start_value
                    .map(|v| to_u64(v, "rounds.start_value"))
                    .transpose()?,
                final_return: None,
            });
        }
        IndexState::resumed(def, id, value, last_step_ts, members, rounds)
    }

    /// Write one step in one transaction.
    pub fn write_step(&mut self, report: &StepReport) -> Result<(), KeeperError> {
        let src = self.source;
        let ts = report.step_ts;
        let tx = self
            .conn
            .transaction()
            .map_err(KeeperError::db("begin step"))?;
        write_traders(&tx, ts, &report.traders, src)?;
        for ix in &report.indexes {
            let value = to_i64(ix.outcome.value, "index value")?;
            tx.execute(
                "INSERT INTO indexes (id, name, value, last_step_ts, source) VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, value = excluded.value, \
                 last_step_ts = excluded.last_step_ts, source = excluded.source",
                params![ix.id, ix.name, value, ts, src],
            )
            .map_err(KeeperError::db(format!("upsert index {}", ix.id)))?;
            tx.execute(
                "INSERT INTO index_history (index_id, ts, value, source) VALUES (?1, ?2, ?3, ?4)",
                params![ix.id, ts, value, src],
            )
            .map_err(KeeperError::db(format!(
                "insert index history {} at {ts}",
                ix.id
            )))?;
            if ix.members_changed {
                tx.execute("DELETE FROM index_members WHERE index_id = ?1", [ix.id])
                    .map_err(KeeperError::db(format!("clear members {}", ix.id)))?;
                for (slot, m) in ix.members.iter().enumerate() {
                    let slot = i64::try_from(slot).map_err(|_| {
                        KeeperError::State(format!("member slot {slot} does not fit i64"))
                    })?;
                    tx.execute(
                        "INSERT INTO index_members (index_id, slot, trader, source) VALUES (?1, ?2, ?3, ?4)",
                        params![ix.id, slot, m.to_string(), src],
                    )
                    .map_err(KeeperError::db(format!("insert member {} {m}", ix.id)))?;
                }
            }
            for r in &ix.round_changes {
                let start_value = r
                    .start_value
                    .map(|v| to_i64(v, "round start value"))
                    .transpose()?;
                tx.execute(
                    "INSERT INTO rounds (index_id, round_id, start_ts, end_ts, status, back_total, \
                     fade_total, matched_total, start_value, final_return, source) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, 0, ?6, ?7, ?8) \
                     ON CONFLICT(index_id, round_id) DO UPDATE SET status = excluded.status, \
                     start_value = excluded.start_value, final_return = excluded.final_return, \
                     source = excluded.source",
                    params![
                        ix.id,
                        r.start_ts,
                        r.start_ts,
                        r.end_ts,
                        r.status.as_db(),
                        start_value,
                        r.final_return,
                        src
                    ],
                )
                .map_err(KeeperError::db(format!("upsert round {} {}", ix.id, r.start_ts)))?;
            }
        }
        tx.commit()
            .map_err(KeeperError::db(format!("commit step {ts}")))
    }

    /// Mirror of the chain for one index, plus the trader rows of a confirmed
    /// step, in one transaction. `ts` is the step time: trader history rows and
    /// new wallets get it. Chain values overwrite older rows: the chain is the
    /// source of truth.
    pub fn write_chain(
        &mut self,
        m: &ChainMirror,
        ts: i64,
        traders: Option<&[TraderRow]>,
    ) -> Result<(), KeeperError> {
        let src = self.source;
        let tx = self
            .conn
            .transaction()
            .map_err(KeeperError::db("begin mirror"))?;
        if let Some(rows) = traders {
            write_traders(&tx, ts, rows, src)?;
        }
        let value = to_i64(m.value, "index value")?;
        tx.execute(
            "INSERT INTO indexes (id, name, value, last_step_ts, source) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, value = excluded.value, \
             last_step_ts = excluded.last_step_ts, source = excluded.source",
            params![m.slug, m.name, value, m.last_step_ts, src],
        )
        .map_err(KeeperError::db(format!("upsert index {}", m.slug)))?;
        tx.execute("DELETE FROM index_members WHERE index_id = ?1", [m.slug])
            .map_err(KeeperError::db(format!("clear members {}", m.slug)))?;
        for (slot, t) in m.members.iter().enumerate() {
            let slot = i64::try_from(slot)
                .map_err(|_| KeeperError::State(format!("member slot {slot} does not fit i64")))?;
            tx.execute(
                "INSERT INTO index_members (index_id, slot, trader, source) VALUES (?1, ?2, ?3, ?4)",
                params![m.slug, slot, t.to_string(), src],
            )
            .map_err(KeeperError::db(format!("insert member {} {t}", m.slug)))?;
        }
        for (ts, v) in &m.history {
            tx.execute(
                "INSERT INTO index_history (index_id, ts, value, source) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(index_id, ts) DO UPDATE SET value = excluded.value, source = excluded.source",
                params![m.slug, ts, to_i64(*v, "history value")?, src],
            )
            .map_err(KeeperError::db(format!("upsert history {} at {ts}", m.slug)))?;
        }
        for r in &m.rounds {
            tx.execute(
                "INSERT INTO rounds (index_id, round_id, start_ts, end_ts, status, back_total, \
                 fade_total, matched_total, start_value, final_return, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(index_id, round_id) DO UPDATE SET end_ts = excluded.end_ts, \
                 status = excluded.status, back_total = excluded.back_total, \
                 fade_total = excluded.fade_total, matched_total = excluded.matched_total, \
                 start_value = excluded.start_value, final_return = excluded.final_return, \
                 source = excluded.source",
                params![
                    m.slug,
                    r.start_ts,
                    r.start_ts,
                    r.end_ts,
                    r.status,
                    to_i64(r.back_total, "back_total")?,
                    to_i64(r.fade_total, "fade_total")?,
                    to_i64(r.matched_total, "matched_total")?,
                    r.start_value
                        .map(|v| to_i64(v, "start_value"))
                        .transpose()?,
                    r.final_return,
                    src
                ],
            )
            .map_err(KeeperError::db(format!(
                "upsert round {} {}",
                m.slug, r.start_ts
            )))?;
        }
        for p in &m.positions {
            let address = p.address.to_string();
            let owner = p.owner.to_string();
            tx.execute(
                "INSERT INTO positions (address, owner, index_id, round_id, side, amount, \
                 offset_amount, matched, claimed, payout, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(address) DO UPDATE SET matched = excluded.matched, \
                 claimed = excluded.claimed, payout = excluded.payout, source = excluded.source",
                params![
                    address,
                    owner,
                    m.slug,
                    p.round_id,
                    p.side,
                    to_i64(p.amount, "amount")?,
                    to_i64(p.offset, "offset")?,
                    p.matched.map(|v| to_i64(v, "matched")).transpose()?,
                    i64::from(p.claimed),
                    p.payout.map(|v| to_i64(v, "payout")).transpose()?,
                    src
                ],
            )
            .map_err(KeeperError::db(format!("upsert position {address}")))?;
            tx.execute(
                "INSERT INTO wallets (pubkey, first_seen_ts, source) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(pubkey) DO NOTHING",
                params![owner, ts, src],
            )
            .map_err(KeeperError::db(format!("insert wallet {owner}")))?;
        }
        tx.commit()
            .map_err(KeeperError::db(format!("commit mirror {}", m.slug)))
    }

    /// Preset names recorded for rounds starting at or after `from_ts`.
    pub fn preset_labels(&self, from_ts: i64) -> Result<Vec<PresetLabel>, KeeperError> {
        let mut stmt = self
            .conn
            .prepare("SELECT round, name, start_ts FROM combo_presets WHERE start_ts >= ?1")
            .map_err(KeeperError::db("prepare combo_presets"))?;
        let raw = stmt
            .query_map([from_ts], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            })
            .map_err(KeeperError::db("read combo_presets"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(KeeperError::db("read combo_presets"))?;
        raw.into_iter()
            .map(|(round, name, start_ts)| {
                let round = round.parse::<Pubkey>().map_err(|e| {
                    KeeperError::DbContents(format!("combo_presets.round {round:?}: {e}"))
                })?;
                Ok(PresetLabel {
                    round,
                    name,
                    start_ts,
                })
            })
            .collect()
    }

    /// Records the preset name of a round (after its `open_combo_round`
    /// confirmed, or when the same members were already open).
    pub fn record_preset(
        &mut self,
        round: &Pubkey,
        name: &str,
        start_ts: i64,
    ) -> Result<(), KeeperError> {
        self.conn
            .execute(
                "INSERT INTO combo_presets (round, name, start_ts, source) VALUES (?1, ?2, ?3, ?4)",
                params![round.to_string(), name, start_ts, self.source],
            )
            .map_err(KeeperError::db(format!("record preset {name} {round}")))?;
        Ok(())
    }

    /// Mirror of the combo accounts, the universe rows of a confirmed feed
    /// step (replaced as a whole) and trader rows, in one transaction. Chain
    /// values overwrite older rows. A round this step could not replay keeps
    /// its last `live_ts` / `live_return` and its history.
    pub fn write_combos(
        &mut self,
        m: &ComboMirror,
        universe: Option<(&[UniverseRow], u64)>,
        ts: i64,
        traders: Option<&[TraderRow]>,
    ) -> Result<(), KeeperError> {
        let src = self.source;
        let tx = self
            .conn
            .transaction()
            .map_err(KeeperError::db("begin combo mirror"))?;
        if let Some(rows) = traders {
            write_traders(&tx, ts, rows, src)?;
        }
        if let Some((rows, epoch)) = universe {
            tx.execute("DELETE FROM universe", [])
                .map_err(KeeperError::db("clear universe"))?;
            for u in rows {
                tx.execute(
                    "INSERT INTO universe (slot, pubkey, authority, equity, w_sol_bps, w_btc_bps, \
                     w_eth_bps, net_exposure_bps, epoch, updated_ts, source) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        u.slot,
                        u.pubkey.to_string(),
                        u.authority.to_string(),
                        u.equity,
                        u.weights[0],
                        u.weights[1],
                        u.weights[2],
                        u.net_exposure_bps,
                        to_i64(epoch, "universe epoch")?,
                        ts,
                        src
                    ],
                )
                .map_err(KeeperError::db(format!("insert universe slot {}", u.slot)))?;
            }
        }
        for r in &m.rounds {
            let address = r.address.to_string();
            let members = r
                .members
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(",");
            tx.execute(
                "INSERT INTO combo_rounds (address, members, universe_epoch, opener, start_ts, \
                 end_ts, status, back_total, fade_total, matched_total, refund_only, end_value, \
                 final_return, live_ts, live_return, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
                 ON CONFLICT(address) DO UPDATE SET status = excluded.status, \
                 back_total = excluded.back_total, fade_total = excluded.fade_total, \
                 matched_total = excluded.matched_total, refund_only = excluded.refund_only, \
                 end_value = excluded.end_value, final_return = excluded.final_return, \
                 live_ts = COALESCE(excluded.live_ts, combo_rounds.live_ts), \
                 live_return = COALESCE(excluded.live_return, combo_rounds.live_return), \
                 source = excluded.source",
                params![
                    address,
                    members,
                    to_i64(r.universe_epoch, "universe_epoch")?,
                    r.opener.to_string(),
                    r.start_ts,
                    r.end_ts,
                    r.status,
                    to_i64(r.back_total, "back_total")?,
                    to_i64(r.fade_total, "fade_total")?,
                    to_i64(r.matched_total, "matched_total")?,
                    i64::from(r.refund_only),
                    r.end_value.map(|v| to_i64(v, "end_value")).transpose()?,
                    r.final_return,
                    r.live.map(|(t, _)| t),
                    r.live.map(|(_, v)| v),
                    src
                ],
            )
            .map_err(KeeperError::db(format!("upsert combo round {address}")))?;
        }
        for (round, t, v) in &m.history {
            tx.execute(
                "INSERT INTO combo_history (round, ts, value, source) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(round, ts) DO UPDATE SET value = excluded.value, source = excluded.source",
                params![round.to_string(), t, to_i64(*v, "combo value")?, src],
            )
            .map_err(KeeperError::db(format!("upsert combo history {round} at {t}")))?;
        }
        for p in &m.positions {
            let address = p.address.to_string();
            let owner = p.owner.to_string();
            tx.execute(
                "INSERT INTO combo_positions (address, owner, round, side, amount, offset_amount, \
                 matched, claimed, payout, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
                 ON CONFLICT(address) DO UPDATE SET matched = excluded.matched, \
                 claimed = excluded.claimed, payout = excluded.payout, source = excluded.source",
                params![
                    address,
                    owner,
                    p.round.to_string(),
                    p.side,
                    to_i64(p.amount, "amount")?,
                    to_i64(p.offset, "offset")?,
                    p.matched.map(|v| to_i64(v, "matched")).transpose()?,
                    i64::from(p.claimed),
                    p.payout.map(|v| to_i64(v, "payout")).transpose()?,
                    src
                ],
            )
            .map_err(KeeperError::db(format!("upsert combo position {address}")))?;
            tx.execute(
                "INSERT INTO wallets (pubkey, first_seen_ts, source) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(pubkey) DO NOTHING",
                params![owner, ts, src],
            )
            .map_err(KeeperError::db(format!("insert wallet {owner}")))?;
        }
        tx.commit()
            .map_err(KeeperError::db(format!("commit combo mirror at {ts}")))
    }
}
