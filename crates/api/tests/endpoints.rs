//! Each endpoint against an in-memory DB with known rows: status code and
//! exact JSON shape. Plus seed-demo consistency checks.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tower::ServiceExt;

use api::{open_memory, router, seed, Db};

/// 2^53 + 1: not representable as an f64, so it proves amounts travel as strings.
const BIG: i64 = 9_007_199_254_740_993;

fn pk(n: u8) -> String {
    bs58::encode([n; 32]).into_string()
}

fn fixture() -> Connection {
    let conn = open_memory().expect("schema");
    let (t1, t2, owner, other) = (pk(1), pk(2), pk(3), pk(4));
    conn.execute_batch(&format!(
        "INSERT INTO indexes VALUES ('idx-a', 'Index A', 1050000000, 100000, 'test');
         INSERT INTO indexes VALUES ('idx-b', 'Index B', 1000000000, 100000, 'test');
         INSERT INTO index_members VALUES ('idx-a', 1, '{t1}', 'test');
         INSERT INTO index_members VALUES ('idx-a', 0, '{t2}', 'test');
         INSERT INTO index_history VALUES ('idx-a', 13000, 900000000, 'test');
         INSERT INTO index_history VALUES ('idx-a', 13600, 1000000000, 'test');
         INSERT INTO index_history VALUES ('idx-a', 100000, 1050000000, 'test');
         INSERT INTO index_history VALUES ('idx-b', 99940, 990000000, 'test');
         INSERT INTO index_history VALUES ('idx-b', 100000, 1000000000, 'test');
         INSERT INTO traders VALUES ('{t1}', -5000000, -5000, 12000, 0, 100000, 'test');
         INSERT INTO traders VALUES ('{t2}', 7000000, 0, 0, 0, 100000, 'test');
         INSERT INTO trader_positions VALUES ('{t1}', 'BTC', 2000000, 190000000000, 'test');
         INSERT INTO trader_positions VALUES ('{t1}', 'SOL', -150000000, -210000000, 'test');
         INSERT INTO trader_history VALUES ('{t1}', 200, -4000000, -4000, 11000, 0, 'test');
         INSERT INTO trader_history VALUES ('{t1}', 100, 1000000, 0, 10000, 0, 'test');
         INSERT INTO rounds VALUES ('idx-a', 5, 0, 86400, 'settled', 3000000, 2000000, 2000000,
                                    1000000000, -12345678, 'test');
         INSERT INTO rounds VALUES ('idx-a', 6, 90000, 176400, 'open', {BIG}, 0, 0, NULL, NULL, 'test');
         INSERT INTO positions VALUES ('{p1}', '{owner}', 'idx-a', 5, 'back', 3000000, 0, 2000000,
                                       1, 2876543, 'test');
         INSERT INTO positions VALUES ('{p2}', '{owner}', 'idx-a', 6, 'back', {BIG}, 0, NULL,
                                       0, NULL, 'test');
         INSERT INTO positions VALUES ('{p3}', '{other}', 'idx-a', 5, 'fade', 2000000, 0, 2000000,
                                       0, 2123456, 'test');
         INSERT INTO wallets VALUES ('{owner}', 0, 'test');
         INSERT INTO wallets VALUES ('{other}', 0, 'test');",
        p1 = pk(11),
        p2 = pk(12),
        p3 = pk(13),
    ))
    .expect("fixture rows");
    conn
}

async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).expect("request"))
        .await
        .expect("response");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let v = serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("{uri}: body is not JSON ({e}): {bytes:?}"));
    (status, v)
}

fn app() -> Router {
    router(Db::new(fixture()))
}

#[tokio::test]
async fn indexes_list() {
    let (s, v) = get(&app(), "/indexes").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"id": "idx-a", "name": "Index A", "members": [pk(2), pk(1)],
             "value": "1050000000", "change_24h_bps": 500},
            {"id": "idx-b", "name": "Index B", "members": [],
             "value": "1000000000", "change_24h_bps": null}
        ])
    );
}

#[tokio::test]
async fn index_history_ranges() {
    let app = app();
    let (s, v) = get(&app, "/indexes/idx-a/history").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"ts": 13000, "value": "900000000"},
            {"ts": 13600, "value": "1000000000"},
            {"ts": 100000, "value": "1050000000"}
        ])
    );
    let (s, v) = get(&app, "/indexes/idx-a/history?from=13600&to=13600").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!([{"ts": 13600, "value": "1000000000"}]));
    let (s, v) = get(&app, "/indexes/idx-a/history?from=13601").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!([{"ts": 100000, "value": "1050000000"}]));

    let (s, v) = get(&app, "/indexes/idx-a/history?from=5&to=4").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().is_some());
    let (s, v) = get(&app, "/indexes/nope/history").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(v["error"].as_str().is_some());
}

#[tokio::test]
async fn index_history_too_many_rows_is_400() {
    let mut conn = fixture();
    let tx = conn.transaction().expect("tx");
    for i in 0..=api::routes::MAX_HISTORY_ROWS {
        tx.execute(
            "INSERT INTO index_history VALUES ('idx-b', ?1, 1000000000, 'test')",
            params![200_000 + i],
        )
        .expect("row");
    }
    tx.commit().expect("commit");
    let app = router(Db::new(conn));
    let (s, v) = get(&app, "/indexes/idx-b/history").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap_or("").contains("narrow"));
    let (s, _) = get(&app, "/indexes/idx-b/history?from=200000&to=200010").await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn index_rounds() {
    let app = app();
    let (s, v) = get(&app, "/indexes/idx-a/rounds").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"round_id": 6, "start_ts": 90000, "end_ts": 176400, "status": "open",
             "back_total": BIG.to_string(), "fade_total": "0", "matched_total": "0",
             "start_value": null, "final_return": null},
            {"round_id": 5, "start_ts": 0, "end_ts": 86400, "status": "settled",
             "back_total": "3000000", "fade_total": "2000000", "matched_total": "2000000",
             "start_value": "1000000000", "final_return": "-12345678"}
        ])
    );
    let (s, v) = get(&app, "/indexes/idx-b/rounds").await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
    let (s, _) = get(&app, "/indexes/nope/rounds").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn trader_snapshot() {
    let app = app();
    let (s, v) = get(&app, &format!("/traders/{}", pk(1))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!({
            "pubkey": pk(1),
            "equity": "-5000000",
            "positions": [
                {"asset": "SOL", "base_size": "-150000000", "notional": "-210000000"},
                {"asset": "BTC", "base_size": "2000000", "notional": "190000000000"}
            ],
            "weights_bps": [-5000, 12000, 0]
        })
    );
    let (s, _) = get(&app, &format!("/traders/{}", pk(9))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, v) = get(&app, "/traders/not-a-pubkey").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().is_some());
    // Valid base58 but 3 bytes long.
    let (s, _) = get(&app, "/traders/abc").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn trader_history() {
    let app = app();
    let (s, v) = get(&app, &format!("/traders/{}/history", pk(1))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"ts": 100, "equity": "1000000", "weights_bps": [0, 10000, 0]},
            {"ts": 200, "equity": "-4000000", "weights_bps": [-4000, 11000, 0]}
        ])
    );
    let (s, v) = get(&app, &format!("/traders/{}/history", pk(2))).await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
    let (s, _) = get(&app, &format!("/traders/{}/history", pk(9))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn positions_by_owner() {
    let app = app();
    let (s, v) = get(&app, &format!("/positions/{}", pk(3))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"kind": "index", "round": null, "round_id": 6, "index_id": "idx-a", "side": "back",
             "amount": BIG.to_string(), "matched": null, "claimed": false, "payout": null},
            {"kind": "index", "round": null, "round_id": 5, "index_id": "idx-a", "side": "back",
             "amount": "3000000", "matched": "2000000", "claimed": true, "payout": "2876543"}
        ])
    );
    let (s, v) = get(&app, &format!("/positions/{}", pk(9))).await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
    let (s, _) = get(&app, "/positions/0OIl").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn stats() {
    let (s, v) = get(&app(), "/stats").await;
    assert_eq!(s, StatusCode::OK);
    let volume = (BIG as i128 + 3_000_000 + 2_000_000).to_string();
    assert_eq!(
        v,
        json!({"wallets": 2, "deposits": 3, "volume": volume, "settled_rounds": 1})
    );
}

#[tokio::test]
async fn stats_empty_db() {
    let app = router(Db::new(open_memory().expect("schema")));
    let (s, v) = get(&app, "/stats").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!({"wallets": 0, "deposits": 0, "volume": "0", "settled_rounds": 0}));
    let (s, v) = get(&app, "/indexes").await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
}

#[tokio::test]
async fn cors_allows_any_origin() {
    let resp = app()
        .oneshot(
            Request::get("/stats")
                .header("origin", "http://localhost:3000")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("access-control-allow-origin")
            .and_then(|h| h.to_str().ok()),
        Some("*")
    );
}

#[test]
fn schema_rejects_negative_amount() {
    let conn = fixture();
    let r = conn.execute(
        "INSERT INTO rounds VALUES ('idx-b', 1, 0, 10, 'open', -1, 0, 0, NULL, NULL, 'test')",
        [],
    );
    assert!(r.is_err(), "CHECK (back_total >= 0) must reject -1");
}

// ---------- seed-demo ----------

const NOW: i64 = 1_765_000_000; // fixed clock, deterministic seed

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).expect(sql)
}

#[test]
fn seed_demo_is_idempotent_and_keeps_other_rows() {
    let mut conn = fixture();
    let before_test_rows = count(&conn, "SELECT COUNT(*) FROM positions WHERE source = 'test'");
    let a = seed::seed_demo(&mut conn, NOW).expect("seed 1");
    let b = seed::seed_demo(&mut conn, NOW).expect("seed 2");
    assert_eq!(a, b);
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM positions WHERE source = 'demo'"),
        a.positions as i64
    );
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM positions WHERE source = 'test'"),
        before_test_rows
    );
    assert_eq!(a.indexes, 2);
    assert_eq!(a.traders, 12);
    assert_eq!(a.rounds, 2 * 49);
    // 48 h of minute steps, both ends included, per index.
    assert_eq!(a.index_history, 2 * (48 * 60 + 1));
}

#[test]
fn seed_demo_rows_are_consistent() {
    let mut conn = open_memory().expect("schema");
    seed::seed_demo(&mut conn, NOW).expect("seed");

    // Side totals equal the sum of deposits per side.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM rounds r WHERE back_total != \
               (SELECT COALESCE(SUM(amount),0) FROM positions p WHERE p.index_id = r.index_id \
                AND p.round_id = r.round_id AND side = 'back') \
             OR fade_total != \
               (SELECT COALESCE(SUM(amount),0) FROM positions p WHERE p.index_id = r.index_id \
                AND p.round_id = r.round_id AND side = 'fade')"
        ),
        0
    );
    // Started rounds: matched_total = min(back, fade); open: 0 and no start value.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM rounds WHERE status != 'open' \
             AND matched_total != MIN(back_total, fade_total)"
        ),
        0
    );
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM rounds WHERE status = 'open' \
             AND (matched_total != 0 OR start_value IS NOT NULL)"
        ),
        0
    );
    // Per side, matched amounts sum to matched_total.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM rounds r WHERE status != 'open' AND matched_total != \
               (SELECT SUM(matched) FROM positions p WHERE p.index_id = r.index_id \
                AND p.round_id = r.round_id AND side = 'back')"
        ),
        0
    );
    // matched <= amount, payout in [0, 2*amount], claimed only when settled.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM positions WHERE matched > amount \
             OR payout < 0 OR payout > 2 * amount OR (claimed = 1 AND payout IS NULL)"
        ),
        0
    );
    // Settled rounds have a final return within ±20%.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM rounds WHERE status = 'settled' \
             AND (final_return IS NULL OR ABS(final_return) >= 200000000)"
        ),
        0
    );
    let statuses: Vec<(String, i64)> = conn
        .prepare("SELECT status, COUNT(*) FROM rounds WHERE index_id = 'top10-size' GROUP BY status ORDER BY status")
        .expect("prepare")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    // NOW is not on an hour boundary: 24 live (incl. the one started this hour),
    // 24 settled, 1 open.
    assert_eq!(
        statuses,
        vec![("live".into(), 24), ("open".into(), 1), ("settled".into(), 24)]
    );
}

#[tokio::test]
async fn seed_demo_serves_every_endpoint() {
    let mut conn = open_memory().expect("schema");
    seed::seed_demo(&mut conn, NOW).expect("seed");
    let trader: String = conn
        .query_row("SELECT trader FROM index_members ORDER BY index_id, slot LIMIT 1", [], |r| r.get(0))
        .expect("member");
    let owner: String = conn
        .query_row("SELECT owner FROM positions ORDER BY address LIMIT 1", [], |r| r.get(0))
        .expect("owner");
    let app = router(Db::new(conn));

    let (s, v) = get(&app, "/indexes").await;
    assert_eq!(s, StatusCode::OK);
    let list = v.as_array().expect("array");
    assert_eq!(list.len(), 2);
    for ix in list {
        assert_eq!(ix["members"].as_array().map(Vec::len), Some(10));
        assert!(ix["value"].as_str().and_then(|s| s.parse::<u64>().ok()).is_some());
        assert!(ix["change_24h_bps"].is_i64());
    }
    for uri in [
        "/indexes/top10-size/history".to_string(),
        "/indexes/top10-equity/rounds".to_string(),
        format!("/traders/{trader}"),
        format!("/traders/{trader}/history"),
        format!("/positions/{owner}"),
        "/stats".to_string(),
    ] {
        let (s, v) = get(&app, &uri).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {v}");
    }
    let (_, v) = get(&app, &format!("/traders/{trader}/history")).await;
    assert_eq!(v.as_array().map(Vec::len), Some(49));
    let (_, v) = get(&app, "/stats").await;
    assert_eq!(v["wallets"], json!(6));
    assert_eq!(v["settled_rounds"], json!(48));
}
