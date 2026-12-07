//! Round 3 endpoints (`/universe`, `/combos`, `/combos/{round}`,
//! `/combos/{round}/history`, combo rows in `/positions/{owner}`) against an
//! in-memory DB with known rows: status code and exact JSON.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tower::ServiceExt;

use api::{open_memory, router, Db};

/// 2^53 + 1: not representable as an f64, so it proves amounts travel as strings.
const BIG: i64 = 9_007_199_254_740_993;

fn pk(n: u8) -> String {
    bs58::encode([n; 32]).into_string()
}

/// Round A: settled preset "Top 5". Round B: live user-made combo.
/// Round C: open preset "Biggest longs". Round D: refund-only.
fn fixture() -> Connection {
    let conn = open_memory().expect("schema");
    let (ra, rb, rc, rd) = (pk(21), pk(22), pk(23), pk(24));
    let (owner, other) = (pk(3), pk(4));
    conn.execute_batch(&format!(
        "INSERT INTO universe VALUES (1, '{t2}', '{o2}', NULL, 0, 0, 0, 0, 1, 1000, 'test');
         INSERT INTO universe VALUES (0, '{t1}', '{o1}', 5000000, -5000, 12000, 0, 17000, 1, 1000, 'test');
         INSERT INTO combo_rounds VALUES ('{ra}', '0,1,2,3,4', 1, '{op}', 600, 900, 'settled',
             3000000, 2000000, 2000000, 0, 1012000000, 12000000, 900, 12000000, 'test');
         INSERT INTO combo_rounds VALUES ('{rb}', '2,5,7,9,11', 1, '{owner}', 1200, 1500, 'live',
             {BIG}, 5000000, 5000000, 0, NULL, NULL, 1260, -3000000, 'test');
         INSERT INTO combo_rounds VALUES ('{rc}', '1,3,5,7,9,11', 1, '{op}', 1800, 2100, 'open',
             0, 0, 0, 0, NULL, NULL, NULL, NULL, 'test');
         INSERT INTO combo_rounds VALUES ('{rd}', '0,1,2,3,4', 1, '{op}', 1200, 1500, 'settled',
             7000000, 0, 0, 1, NULL, 0, NULL, NULL, 'test');
         INSERT INTO combo_presets VALUES ('{ra}', 'Top 5', 600, 'test');
         INSERT INTO combo_presets VALUES ('{rc}', 'Biggest longs', 1800, 'test');
         INSERT INTO combo_presets VALUES ('{rd}', 'Top 5', 1200, 'test');
         INSERT INTO combo_history VALUES ('{ra}', 660, 1004000000, 'test');
         INSERT INTO combo_history VALUES ('{ra}', 600, 1000000000, 'test');
         INSERT INTO combo_history VALUES ('{ra}', 900, 1012000000, 'test');
         INSERT INTO combo_positions VALUES ('{p1}', '{owner}', '{ra}', 'back', 3000000, 0, 2000000,
             1, 2120000, 'test');
         INSERT INTO combo_positions VALUES ('{p2}', '{owner}', '{rb}', 'fade', 5000000, 0, 5000000,
             0, NULL, 'test');
         INSERT INTO combo_positions VALUES ('{p3}', '{other}', '{ra}', 'fade', 2000000, 0, 2000000,
             0, 1880000, 'test');",
        t1 = pk(1),
        t2 = pk(2),
        o1 = pk(101),
        o2 = pk(102),
        op = pk(200),
        p1 = pk(31),
        p2 = pk(32),
        p3 = pk(33),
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

fn round_a() -> Value {
    json!({"round": pk(21), "members": [0, 1, 2, 3, 4], "name": "Top 5",
           "start_ts": 600, "end_ts": 900, "status": "settled",
           "back_total": "3000000", "fade_total": "2000000", "matched_total": "2000000",
           "refund_only": false, "live_ts": 900, "live_return": "12000000",
           "final_return": "12000000"})
}

fn round_b() -> Value {
    json!({"round": pk(22), "members": [2, 5, 7, 9, 11], "name": null,
           "start_ts": 1200, "end_ts": 1500, "status": "live",
           "back_total": BIG.to_string(), "fade_total": "5000000", "matched_total": "5000000",
           "refund_only": false, "live_ts": 1260, "live_return": "-3000000",
           "final_return": null})
}

fn round_c() -> Value {
    json!({"round": pk(23), "members": [1, 3, 5, 7, 9, 11], "name": "Biggest longs",
           "start_ts": 1800, "end_ts": 2100, "status": "open",
           "back_total": "0", "fade_total": "0", "matched_total": "0",
           "refund_only": false, "live_ts": null, "live_return": null,
           "final_return": null})
}

fn round_d() -> Value {
    json!({"round": pk(24), "members": [0, 1, 2, 3, 4], "name": "Top 5",
           "start_ts": 1200, "end_ts": 1500, "status": "settled",
           "back_total": "7000000", "fade_total": "0", "matched_total": "0",
           "refund_only": true, "live_ts": null, "live_return": null,
           "final_return": "0"})
}

#[tokio::test]
async fn universe_by_slot() {
    let (s, v) = get(&app(), "/universe").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"slot": 0, "pubkey": pk(1), "authority": pk(101), "equity": "5000000",
             "weights_bps": [-5000, 12000, 0], "net_exposure_bps": 17000},
            {"slot": 1, "pubkey": pk(2), "authority": pk(102), "equity": null,
             "weights_bps": [0, 0, 0], "net_exposure_bps": 0}
        ])
    );
    let empty = router(Db::new(open_memory().expect("schema")));
    let (s, v) = get(&empty, "/universe").await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
}

#[tokio::test]
async fn combos_list_newest_first_with_status_filter() {
    let app = app();
    let (s, v) = get(&app, "/combos").await;
    assert_eq!(s, StatusCode::OK);
    // start_ts DESC, then round address ascending (pk(22) < pk(24) in base58).
    let mut same_start = [round_b(), round_d()];
    same_start.sort_by(|a, b| a["round"].as_str().cmp(&b["round"].as_str()));
    let [first, second] = same_start;
    assert_eq!(v, json!([round_c(), first, second, round_a()]));

    let (s, v) = get(&app, "/combos?status=open").await;
    assert_eq!((s, v), (StatusCode::OK, json!([round_c()])));
    let (s, v) = get(&app, "/combos?status=live").await;
    assert_eq!((s, v), (StatusCode::OK, json!([round_b()])));
    let (s, v) = get(&app, "/combos?status=settled").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v.as_array().map(Vec::len), Some(2));
    let (s, v) = get(&app, "/combos?status=bogus").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap_or("").contains("status"), "{v}");
}

#[tokio::test]
async fn one_combo_and_its_history() {
    let app = app();
    let (s, v) = get(&app, &format!("/combos/{}", pk(21))).await;
    assert_eq!((s, v), (StatusCode::OK, round_a()));
    let (s, _) = get(&app, &format!("/combos/{}", pk(99))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = get(&app, "/combos/not-a-pubkey").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let (s, v) = get(&app, &format!("/combos/{}/history", pk(21))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"ts": 600, "value": "1000000000"},
            {"ts": 660, "value": "1004000000"},
            {"ts": 900, "value": "1012000000"}
        ])
    );
    let (s, v) = get(&app, &format!("/combos/{}/history?from=601&to=900", pk(21))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([{"ts": 660, "value": "1004000000"}, {"ts": 900, "value": "1012000000"}])
    );
    let (s, _) = get(&app, &format!("/combos/{}/history?from=9&to=8", pk(21))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = get(&app, &format!("/combos/{}/history", pk(23))).await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
    let (s, _) = get(&app, &format!("/combos/{}/history", pk(99))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn positions_list_index_and_combo_rows_newest_first() {
    let conn = fixture();
    // One index position for the same owner, round start 1000.
    conn.execute_batch(&format!(
        "INSERT INTO indexes VALUES ('idx-a', 'Index A', 1000000000, 1000, 'test');
         INSERT INTO rounds VALUES ('idx-a', 1000, 1000, 1300, 'live', 4000000, 4000000, 4000000,
                                    1000000000, NULL, 'test');
         INSERT INTO positions VALUES ('{p}', '{owner}', 'idx-a', 1000, 'back', 4000000, 0,
                                       4000000, 0, NULL, 'test');",
        p = pk(41),
        owner = pk(3)
    ))
    .expect("index rows");
    let app = router(Db::new(conn));
    let (s, v) = get(&app, &format!("/positions/{}", pk(3))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!([
            {"kind": "combo", "round": pk(22), "round_id": 1200, "index_id": null,
             "side": "fade", "amount": "5000000", "matched": "5000000", "claimed": false,
             "payout": null},
            {"kind": "index", "round": null, "round_id": 1000, "index_id": "idx-a",
             "side": "back", "amount": "4000000", "matched": "4000000", "claimed": false,
             "payout": null},
            {"kind": "combo", "round": pk(21), "round_id": 600, "index_id": null,
             "side": "back", "amount": "3000000", "matched": "2000000", "claimed": true,
             "payout": "2120000"}
        ])
    );
}

#[tokio::test]
async fn stats_count_combo_deposits_and_settled_combo_rounds() {
    let (s, v) = get(&app(), "/stats").await;
    assert_eq!(s, StatusCode::OK);
    // 3 combo positions, 3 + 5 + 2 USDC; 2 settled combo rounds; no wallets rows.
    assert_eq!(
        v,
        json!({"wallets": 0, "deposits": 3, "volume": "10000000", "settled_rounds": 2})
    );
}

#[test]
fn schema_rejects_a_bad_combo_row() {
    let conn = fixture();
    let r = conn.execute(
        "INSERT INTO combo_rounds VALUES (?1, '0,1,2,3,4', 1, 'x', 10, 5, 'open', 0, 0, 0, 0,
                                          NULL, NULL, NULL, NULL, 'test')",
        params![pk(77)],
    );
    assert!(r.is_err(), "CHECK (end_ts > start_ts) must reject end before start");
    let r = conn.execute(
        "INSERT INTO universe VALUES (20, ?1, 'a', 0, 0, 0, 0, 0, 1, 0, 'test')",
        params![pk(78)],
    );
    assert!(r.is_err(), "CHECK (slot < 20) must reject slot 20");
}
