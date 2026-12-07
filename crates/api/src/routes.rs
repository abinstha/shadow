//! HTTP routes. JSON, snake_case. Amounts and scaled values (index value,
//! returns, equity, sizes) are decimal strings of base units so JavaScript
//! never loses precision. Timestamps, bps and counts are JSON numbers.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::db::{as_u64, Db};
use crate::error::ApiError;

/// Upper bound on rows in one history response. A wider range is a 400 that
/// asks the caller to narrow `from`/`to`; the API never truncates silently.
pub const MAX_HISTORY_ROWS: i64 = 20_000;

const DAY_SECS: i64 = 86_400;

pub fn router(db: Db) -> Router {
    Router::new()
        .route("/indexes", get(list_indexes))
        .route("/indexes/{id}/history", get(index_history))
        .route("/indexes/{id}/rounds", get(index_rounds))
        .route("/traders/{pubkey}", get(trader))
        .route("/traders/{pubkey}/history", get(trader_history))
        .route("/positions/{owner}", get(positions))
        .route("/universe", get(universe))
        .route("/combos", get(list_combos))
        .route("/combos/{round}", get(one_combo))
        .route("/combos/{round}/history", get(combo_history))
        .route("/stats", get(stats))
        .layer(TraceLayer::new_for_http())
        // Dev: the web app runs on another origin.
        .layer(CorsLayer::permissive())
        .with_state(db)
}

// ---------- response types ----------

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct IndexOut {
    pub id: String,
    pub name: String,
    pub members: Vec<String>,
    /// 1e9 scale.
    pub value: String,
    /// Change of `value` over the last 24 h in bps (truncated toward zero).
    /// `null` when the history does not reach back 24 h.
    pub change_24h_bps: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ValuePoint {
    pub ts: i64,
    pub value: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct RoundOut {
    pub round_id: u64,
    pub start_ts: i64,
    pub end_ts: i64,
    pub status: String,
    pub back_total: String,
    pub fade_total: String,
    pub matched_total: String,
    /// 1e9; `null` while the round is open.
    pub start_value: Option<String>,
    /// 1e9; `null` until settled.
    pub final_return: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct TraderPositionOut {
    pub asset: String,
    /// Signed, 1e8.
    pub base_size: String,
    /// Signed USD at 1e6.
    pub notional: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct TraderOut {
    pub pubkey: String,
    /// Signed USD at 1e6.
    pub equity: String,
    pub positions: Vec<TraderPositionOut>,
    /// `[sol, btc, eth]` in bps.
    pub weights_bps: [i32; 3],
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct TraderPointOut {
    pub ts: i64,
    pub equity: String,
    pub weights_bps: [i32; 3],
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct PositionOut {
    /// `"index"` or `"combo"`.
    pub kind: String,
    /// Combo positions: the ComboRound account. `null` for index positions.
    pub round: Option<String>,
    /// Round start (`start_ts`); for index rounds also the round id.
    pub round_id: u64,
    /// Index positions: the index id. `null` for combo positions.
    pub index_id: Option<String>,
    pub side: String,
    pub amount: String,
    /// `null` until the round starts.
    pub matched: Option<String>,
    pub claimed: bool,
    /// Matched payout plus unmatched refund; `null` until settled.
    pub payout: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct StatsOut {
    /// Distinct wallets seen (faucet or deposit).
    pub wallets: u64,
    /// Number of deposits (index and combo position rows).
    pub deposits: u64,
    /// Sum of all deposit amounts, USDC base units.
    pub volume: String,
    pub settled_rounds: u64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct UniverseOut {
    pub slot: u8,
    pub pubkey: String,
    pub authority: String,
    /// Signed USD at 1e6. `null` when the trader was not in the active set at
    /// the last step (its weights are then 0).
    pub equity: Option<String>,
    /// `[sol, btc, eth]` in bps, as posted in the last `post_feed`.
    pub weights_bps: [i32; 3],
    /// Sum of |weights| in bps.
    pub net_exposure_bps: i64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ComboOut {
    /// ComboRound account.
    pub round: String,
    /// Universe slots, ascending.
    pub members: Vec<u8>,
    /// Preset name (e.g. "Top 10"); `null` for a user-made combo.
    pub name: Option<String>,
    pub start_ts: i64,
    pub end_ts: i64,
    pub status: String,
    pub back_total: String,
    pub fade_total: String,
    pub matched_total: String,
    /// One side was empty at start, or the round expired: full refunds.
    pub refund_only: bool,
    /// Last step of the off-chain replay; `null` before the first step.
    pub live_ts: Option<i64>,
    /// 1e9 return at `live_ts` (off-chain replay, for display).
    pub live_return: Option<String>,
    /// 1e9; `null` until settled. The on-chain settle is the source of truth.
    pub final_return: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RangeQuery {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

// ---------- helpers ----------

fn check_pubkey(s: &str) -> Result<(), ApiError> {
    let bytes = bs58::decode(s)
        .into_vec()
        .map_err(|e| ApiError::BadRequest(format!("invalid pubkey {s:?}: {e}")))?;
    if bytes.len() != 32 {
        return Err(ApiError::BadRequest(format!(
            "invalid pubkey {s:?}: decodes to {} bytes, expected 32",
            bytes.len()
        )));
    }
    Ok(())
}

fn check_range(q: &RangeQuery) -> Result<(), ApiError> {
    if let (Some(from), Some(to)) = (q.from, q.to) {
        if from > to {
            return Err(ApiError::BadRequest(format!("from ({from}) is after to ({to})")));
        }
    }
    Ok(())
}

fn too_many_rows() -> ApiError {
    ApiError::BadRequest(format!(
        "range holds more than {MAX_HISTORY_ROWS} rows; narrow from/to"
    ))
}

fn weight(v: i64, what: &str) -> Result<i32, ApiError> {
    i32::try_from(v).map_err(|_| ApiError::Internal(format!("{what} out of i32 range: {v}")))
}

fn weights(sol: i64, btc: i64, eth: i64) -> Result<[i32; 3], ApiError> {
    Ok([
        weight(sol, "w_sol_bps")?,
        weight(btc, "w_btc_bps")?,
        weight(eth, "w_eth_bps")?,
    ])
}

fn index_exists(conn: &Connection, id: &str) -> Result<bool, ApiError> {
    Ok(conn
        .query_row("SELECT 1 FROM indexes WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

fn trader_exists(conn: &Connection, pubkey: &str) -> Result<bool, ApiError> {
    Ok(conn
        .query_row("SELECT 1 FROM traders WHERE pubkey = ?1", [pubkey], |_| Ok(()))
        .optional()?
        .is_some())
}

/// `(now - old) * 10_000 / old`, truncated toward zero.
pub fn change_bps(old: u64, now: u64) -> Result<i64, ApiError> {
    if old == 0 {
        return Err(ApiError::Internal("index value 24 h ago is zero".into()));
    }
    let diff = i128::from(now) - i128::from(old);
    let bps = diff
        .checked_mul(10_000)
        .and_then(|x| x.checked_div(i128::from(old)))
        .ok_or_else(|| ApiError::Internal("change_24h_bps overflow".into()))?;
    i64::try_from(bps).map_err(|_| ApiError::Internal(format!("change_24h_bps out of range: {bps}")))
}

// ---------- handlers ----------

async fn list_indexes(State(db): State<Db>) -> Result<Json<Vec<IndexOut>>, ApiError> {
    db.run(|conn| {
        let rows: Vec<(String, String, i64, i64)> = conn
            .prepare("SELECT id, name, value, last_step_ts FROM indexes ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;

        let mut members_stmt =
            conn.prepare("SELECT trader FROM index_members WHERE index_id = ?1 ORDER BY slot")?;
        let mut old_stmt = conn.prepare(
            "SELECT value FROM index_history WHERE index_id = ?1 AND ts <= ?2 \
             ORDER BY ts DESC LIMIT 1",
        )?;

        let mut out = Vec::with_capacity(rows.len());
        for (id, name, value, last_step_ts) in rows {
            let value = as_u64(value, &format!("indexes.value ({id})"))?;
            let members: Vec<String> = members_stmt
                .query_map([&id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let since = last_step_ts
                .checked_sub(DAY_SECS)
                .ok_or_else(|| ApiError::Internal(format!("last_step_ts underflow ({id})")))?;
            let old: Option<i64> = old_stmt
                .query_row(params![id, since], |r| r.get(0))
                .optional()?;
            let change_24h_bps = match old {
                Some(old) => Some(change_bps(
                    as_u64(old, &format!("index_history.value ({id})"))?,
                    value,
                )?),
                None => None,
            };
            out.push(IndexOut {
                id,
                name,
                members,
                value: value.to_string(),
                change_24h_bps,
            });
        }
        Ok(Json(out))
    })
    .await
}

async fn index_history(
    State(db): State<Db>,
    Path(id): Path<String>,
    Query(q): Query<RangeQuery>,
) -> Result<Json<Vec<ValuePoint>>, ApiError> {
    check_range(&q)?;
    db.run(move |conn| {
        if !index_exists(conn, &id)? {
            return Err(ApiError::NotFound(format!("index {id:?} not found")));
        }
        let rows: Vec<(i64, i64)> = conn
            .prepare(
                "SELECT ts, value FROM index_history WHERE index_id = ?1 \
                 AND (?2 IS NULL OR ts >= ?2) AND (?3 IS NULL OR ts <= ?3) \
                 ORDER BY ts LIMIT ?4",
            )?
            .query_map(params![id, q.from, q.to, MAX_HISTORY_ROWS + 1], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<_, _>>()?;
        if rows.len() as i64 > MAX_HISTORY_ROWS {
            return Err(too_many_rows());
        }
        rows.into_iter()
            .map(|(ts, value)| {
                Ok(ValuePoint {
                    ts,
                    value: as_u64(value, "index_history.value")?.to_string(),
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()
            .map(Json)
    })
    .await
}

async fn index_rounds(
    State(db): State<Db>,
    Path(id): Path<String>,
) -> Result<Json<Vec<RoundOut>>, ApiError> {
    db.run(move |conn| {
        if !index_exists(conn, &id)? {
            return Err(ApiError::NotFound(format!("index {id:?} not found")));
        }
        type Row = (i64, i64, i64, String, i64, i64, i64, Option<i64>, Option<i64>);
        let rows: Vec<Row> = conn
            .prepare(
                "SELECT round_id, start_ts, end_ts, status, back_total, fade_total, \
                 matched_total, start_value, final_return FROM rounds \
                 WHERE index_id = ?1 ORDER BY start_ts DESC, round_id DESC",
            )?
            .query_map([&id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(|(rid, start_ts, end_ts, status, back, fade, matched, start_value, fret)| {
                Ok(RoundOut {
                    round_id: as_u64(rid, "rounds.round_id")?,
                    start_ts,
                    end_ts,
                    status,
                    back_total: as_u64(back, "rounds.back_total")?.to_string(),
                    fade_total: as_u64(fade, "rounds.fade_total")?.to_string(),
                    matched_total: as_u64(matched, "rounds.matched_total")?.to_string(),
                    start_value: start_value
                        .map(|v| as_u64(v, "rounds.start_value").map(|v| v.to_string()))
                        .transpose()?,
                    final_return: fret.map(|v| v.to_string()),
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()
            .map(Json)
    })
    .await
}

async fn trader(
    State(db): State<Db>,
    Path(pubkey): Path<String>,
) -> Result<Json<TraderOut>, ApiError> {
    check_pubkey(&pubkey)?;
    db.run(move |conn| {
        let row: Option<(i64, i64, i64, i64)> = conn
            .query_row(
                "SELECT equity, w_sol_bps, w_btc_bps, w_eth_bps FROM traders WHERE pubkey = ?1",
                [&pubkey],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((equity, sol, btc, eth)) = row else {
            return Err(ApiError::NotFound(format!("trader {pubkey} not found")));
        };
        let positions: Vec<TraderPositionOut> = conn
            .prepare(
                "SELECT asset, base_size, notional FROM trader_positions WHERE trader = ?1 \
                 ORDER BY CASE asset WHEN 'SOL' THEN 0 WHEN 'BTC' THEN 1 ELSE 2 END",
            )?
            .query_map([&pubkey], |r| {
                Ok(TraderPositionOut {
                    asset: r.get(0)?,
                    base_size: r.get::<_, i64>(1)?.to_string(),
                    notional: r.get::<_, i64>(2)?.to_string(),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Json(TraderOut {
            pubkey,
            equity: equity.to_string(),
            positions,
            weights_bps: weights(sol, btc, eth)?,
        }))
    })
    .await
}

async fn trader_history(
    State(db): State<Db>,
    Path(pubkey): Path<String>,
    Query(q): Query<RangeQuery>,
) -> Result<Json<Vec<TraderPointOut>>, ApiError> {
    check_pubkey(&pubkey)?;
    check_range(&q)?;
    db.run(move |conn| {
        if !trader_exists(conn, &pubkey)? {
            return Err(ApiError::NotFound(format!("trader {pubkey} not found")));
        }
        let rows: Vec<(i64, i64, i64, i64, i64)> = conn
            .prepare(
                "SELECT ts, equity, w_sol_bps, w_btc_bps, w_eth_bps FROM trader_history \
                 WHERE trader = ?1 AND (?2 IS NULL OR ts >= ?2) AND (?3 IS NULL OR ts <= ?3) \
                 ORDER BY ts LIMIT ?4",
            )?
            .query_map(params![pubkey, q.from, q.to, MAX_HISTORY_ROWS + 1], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        if rows.len() as i64 > MAX_HISTORY_ROWS {
            return Err(too_many_rows());
        }
        rows.into_iter()
            .map(|(ts, equity, sol, btc, eth)| {
                Ok(TraderPointOut {
                    ts,
                    equity: equity.to_string(),
                    weights_bps: weights(sol, btc, eth)?,
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()
            .map(Json)
    })
    .await
}

fn claimed_flag(v: i64, what: &str) -> Result<bool, ApiError> {
    match v {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(ApiError::Internal(format!(
            "{what} is {other}, expected 0 or 1"
        ))),
    }
}

fn opt_u64_str(v: Option<i64>, what: &str) -> Result<Option<String>, ApiError> {
    v.map(|v| as_u64(v, what).map(|v| v.to_string())).transpose()
}

/// Index and combo positions of `owner`, newest round first. Rows of the same
/// round start keep index rows first, then the order of each table's query.
async fn positions(
    State(db): State<Db>,
    Path(owner): Path<String>,
) -> Result<Json<Vec<PositionOut>>, ApiError> {
    check_pubkey(&owner)?;
    db.run(move |conn| {
        type Row = (i64, String, String, i64, Option<i64>, i64, Option<i64>);
        let rows: Vec<Row> = conn
            .prepare(
                "SELECT round_id, index_id, side, amount, matched, claimed, payout \
                 FROM positions WHERE owner = ?1 \
                 ORDER BY round_id DESC, index_id, side, address",
            )?
            .query_map([&owner], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut out = rows
            .into_iter()
            .map(|(round_id, index_id, side, amount, matched, claimed, payout)| {
                Ok(PositionOut {
                    kind: "index".into(),
                    round: None,
                    round_id: as_u64(round_id, "positions.round_id")?,
                    index_id: Some(index_id),
                    side,
                    amount: as_u64(amount, "positions.amount")?.to_string(),
                    matched: opt_u64_str(matched, "positions.matched")?,
                    claimed: claimed_flag(claimed, "positions.claimed")?,
                    payout: opt_u64_str(payout, "positions.payout")?,
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()?;

        type ComboRow = (String, i64, String, i64, Option<i64>, i64, Option<i64>);
        let rows: Vec<ComboRow> = conn
            .prepare(
                "SELECT p.round, r.start_ts, p.side, p.amount, p.matched, p.claimed, p.payout \
                 FROM combo_positions p JOIN combo_rounds r ON r.address = p.round \
                 WHERE p.owner = ?1 ORDER BY r.start_ts DESC, p.round, p.side, p.address",
            )?
            .query_map([&owner], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        for (round, start_ts, side, amount, matched, claimed, payout) in rows {
            out.push(PositionOut {
                kind: "combo".into(),
                round: Some(round),
                round_id: as_u64(start_ts, "combo_rounds.start_ts")?,
                index_id: None,
                side,
                amount: as_u64(amount, "combo_positions.amount")?.to_string(),
                matched: opt_u64_str(matched, "combo_positions.matched")?,
                claimed: claimed_flag(claimed, "combo_positions.claimed")?,
                payout: opt_u64_str(payout, "combo_positions.payout")?,
            });
        }
        // Stable: equal round starts keep index rows first.
        out.sort_by_key(|p| std::cmp::Reverse(p.round_id));
        Ok(Json(out))
    })
    .await
}

async fn universe(State(db): State<Db>) -> Result<Json<Vec<UniverseOut>>, ApiError> {
    db.run(|conn| {
        type Row = (i64, String, String, Option<i64>, i64, i64, i64, i64);
        let rows: Vec<Row> = conn
            .prepare(
                "SELECT slot, pubkey, authority, equity, w_sol_bps, w_btc_bps, w_eth_bps, \
                 net_exposure_bps FROM universe ORDER BY slot",
            )?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(|(slot, pubkey, authority, equity, sol, btc, eth, net)| {
                Ok(UniverseOut {
                    slot: u8::try_from(slot)
                        .map_err(|_| ApiError::Internal(format!("universe.slot {slot}")))?,
                    pubkey,
                    authority,
                    equity: equity.map(|e| e.to_string()),
                    weights_bps: weights(sol, btc, eth)?,
                    net_exposure_bps: net,
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()
            .map(Json)
    })
    .await
}

const COMBO_SELECT: &str = "SELECT r.address, r.members, p.name, r.start_ts, r.end_ts, r.status, \
     r.back_total, r.fade_total, r.matched_total, r.refund_only, r.live_ts, r.live_return, \
     r.final_return FROM combo_rounds r LEFT JOIN combo_presets p ON p.round = r.address";

fn parse_members(s: &str) -> Result<Vec<u8>, ApiError> {
    s.split(',')
        .map(|m| {
            m.trim()
                .parse::<u8>()
                .map_err(|e| ApiError::Internal(format!("combo_rounds.members {s:?}: {e}")))
        })
        .collect()
}

fn combo_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ComboRaw> {
    Ok(ComboRaw {
        round: r.get(0)?,
        members: r.get(1)?,
        name: r.get(2)?,
        start_ts: r.get(3)?,
        end_ts: r.get(4)?,
        status: r.get(5)?,
        back: r.get(6)?,
        fade: r.get(7)?,
        matched: r.get(8)?,
        refund_only: r.get(9)?,
        live_ts: r.get(10)?,
        live_return: r.get(11)?,
        final_return: r.get(12)?,
    })
}

struct ComboRaw {
    round: String,
    members: String,
    name: Option<String>,
    start_ts: i64,
    end_ts: i64,
    status: String,
    back: i64,
    fade: i64,
    matched: i64,
    refund_only: i64,
    live_ts: Option<i64>,
    live_return: Option<i64>,
    final_return: Option<i64>,
}

impl ComboRaw {
    fn out(self) -> Result<ComboOut, ApiError> {
        Ok(ComboOut {
            members: parse_members(&self.members)?,
            round: self.round,
            name: self.name,
            start_ts: self.start_ts,
            end_ts: self.end_ts,
            status: self.status,
            back_total: as_u64(self.back, "combo_rounds.back_total")?.to_string(),
            fade_total: as_u64(self.fade, "combo_rounds.fade_total")?.to_string(),
            matched_total: as_u64(self.matched, "combo_rounds.matched_total")?.to_string(),
            refund_only: claimed_flag(self.refund_only, "combo_rounds.refund_only")?,
            live_ts: self.live_ts,
            live_return: self.live_return.map(|v| v.to_string()),
            final_return: self.final_return.map(|v| v.to_string()),
        })
    }
}

/// Combo rounds, newest start first (ties by round address).
async fn list_combos(
    State(db): State<Db>,
    Query(q): Query<StatusQuery>,
) -> Result<Json<Vec<ComboOut>>, ApiError> {
    if let Some(st) = &q.status {
        if !matches!(st.as_str(), "open" | "live" | "settled") {
            return Err(ApiError::BadRequest(format!(
                "status {st:?}: expected open, live or settled"
            )));
        }
    }
    db.run(move |conn| {
        let sql = format!(
            "{COMBO_SELECT} WHERE (?1 IS NULL OR r.status = ?1) ORDER BY r.start_ts DESC, r.address"
        );
        let rows: Vec<ComboRaw> = conn
            .prepare(&sql)?
            .query_map([&q.status], combo_row)?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(ComboRaw::out)
            .collect::<Result<Vec<_>, ApiError>>()
            .map(Json)
    })
    .await
}

fn combo_exists(conn: &Connection, round: &str) -> Result<bool, ApiError> {
    Ok(conn
        .query_row("SELECT 1 FROM combo_rounds WHERE address = ?1", [round], |_| Ok(()))
        .optional()?
        .is_some())
}

async fn one_combo(
    State(db): State<Db>,
    Path(round): Path<String>,
) -> Result<Json<ComboOut>, ApiError> {
    check_pubkey(&round)?;
    db.run(move |conn| {
        let sql = format!("{COMBO_SELECT} WHERE r.address = ?1");
        let row = conn.query_row(&sql, [&round], combo_row).optional()?;
        match row {
            Some(r) => r.out().map(Json),
            None => Err(ApiError::NotFound(format!("combo round {round} not found"))),
        }
    })
    .await
}

/// Off-chain replay of a combo round (keeper), ascending. Starts at
/// `(start_ts, 1_000_000_000)` once the round is live.
async fn combo_history(
    State(db): State<Db>,
    Path(round): Path<String>,
    Query(q): Query<RangeQuery>,
) -> Result<Json<Vec<ValuePoint>>, ApiError> {
    check_pubkey(&round)?;
    check_range(&q)?;
    db.run(move |conn| {
        if !combo_exists(conn, &round)? {
            return Err(ApiError::NotFound(format!("combo round {round} not found")));
        }
        let rows: Vec<(i64, i64)> = conn
            .prepare(
                "SELECT ts, value FROM combo_history WHERE round = ?1 \
                 AND (?2 IS NULL OR ts >= ?2) AND (?3 IS NULL OR ts <= ?3) \
                 ORDER BY ts LIMIT ?4",
            )?
            .query_map(params![round, q.from, q.to, MAX_HISTORY_ROWS + 1], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<_, _>>()?;
        if rows.len() as i64 > MAX_HISTORY_ROWS {
            return Err(too_many_rows());
        }
        rows.into_iter()
            .map(|(ts, value)| {
                Ok(ValuePoint {
                    ts,
                    value: as_u64(value, "combo_history.value")?.to_string(),
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()
            .map(Json)
    })
    .await
}

async fn stats(State(db): State<Db>) -> Result<Json<StatsOut>, ApiError> {
    db.run(|conn| {
        // SUM over zero rows is NULL in SQL; the volume of zero deposits is 0.
        // SQLite raises "integer overflow" if the sum exceeds i64.
        // Index and combo rows both count.
        let (wallets, deposits, volume, settled): (i64, i64, i64, i64) = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM wallets), \
                    (SELECT COUNT(*) FROM positions) + (SELECT COUNT(*) FROM combo_positions), \
                    (SELECT COALESCE(SUM(amount), 0) FROM positions) \
                      + (SELECT COALESCE(SUM(amount), 0) FROM combo_positions), \
                    (SELECT COUNT(*) FROM rounds WHERE status = 'settled') \
                      + (SELECT COUNT(*) FROM combo_rounds WHERE status = 'settled')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        Ok(Json(StatsOut {
            wallets: as_u64(wallets, "wallet count")?,
            deposits: as_u64(deposits, "deposit count")?,
            volume: as_u64(volume, "volume")?.to_string(),
            settled_rounds: as_u64(settled, "settled round count")?,
        }))
    })
    .await
}
