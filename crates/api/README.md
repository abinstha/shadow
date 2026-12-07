# api

## Purpose

- Read-only **HTTP API** for the Shadow web app.
- Stack: **axum 0.8.9** over **SQLite** (rusqlite 0.43, `bundled`).
- The keeper writes the tables. The API only reads them.
- Schema: `schema.sql`. The API creates it on startup if it is missing.

### Why rusqlite and not sqlx

- **No build-time DB:** sqlx macros need a live DB or an offline cache. rusqlite needs neither.
- **Bundled SQLite:** no system library is needed.
- **Simple model:** one connection behind a mutex. Queries run on `spawn_blocking`.
- File DBs use **WAL mode** (write-ahead log), so the keeper can write while the API reads.

## Run

```sh
cargo run -p api -- seed-demo   # fill ./shadow.sqlite with demo rows
cargo run -p api                # serve on 127.0.0.1:8787
```

- `API_ADDR`: bind address. Default `127.0.0.1:8787`.
- `SHADOW_DB`: DB path. Default `./shadow.sqlite`.
- `RUST_LOG`: log filter. Default `info`. An invalid value stops the program.
- **CORS** (cross-origin resource sharing) is open (`*`) for dev.

### Demo data

- `seed-demo` writes deterministic demo rows. Every row has `source = 'demo'`.
- Contents: 2 indexes, 12 traders, 48 h of history, 98 rounds, about 530 deposits, 6 wallets.
- Re-running deletes old demo rows first. Rows from other sources stay.
- Remove demo data: `DELETE FROM <table> WHERE source = 'demo';`
- Demo payouts use floor integer math. Real numbers come from `index-math` via the keeper.

## Endpoints

All responses are JSON in snake_case.

- **Strings:** amounts and scaled values (index value, returns, equity, sizes), as base units.
- **Numbers:** timestamps (unix seconds), bps and counts.
- **Errors:** `{"error": "..."}` with 400 (bad pubkey, range or status), 404 (unknown index, trader or combo round) or 500.

| Route | Response |
| --- | --- |
| `GET /indexes` | `[{id, name, members, value, change_24h_bps}]` |
| `GET /indexes/{id}/history?from=&to=` | `[{ts, value}]`, ascending |
| `GET /indexes/{id}/rounds` | `[{round_id, start_ts, end_ts, status, back_total, fade_total, matched_total, start_value, final_return}]`, newest first |
| `GET /traders/{pubkey}` | `{pubkey, equity, positions:[{asset, base_size, notional}], weights_bps:[sol,btc,eth]}` |
| `GET /traders/{pubkey}/history?from=&to=` | `[{ts, equity, weights_bps}]`, ascending |
| `GET /positions/{owner}` | `[{kind, round, round_id, index_id, side, amount, matched, claimed, payout}]`, newest round first |
| `GET /stats` | `{wallets, deposits, volume, settled_rounds}` |
| `GET /universe` | `[{slot, pubkey, authority, equity, weights_bps:[sol,btc,eth], net_exposure_bps}]`, by slot |
| `GET /combos?status=open\|live\|settled` | `[{round, members:[slot], name, start_ts, end_ts, status, back_total, fade_total, matched_total, refund_only, live_ts, live_return, final_return}]`, newest start first |
| `GET /combos/{round}` | one combo object as above |
| `GET /combos/{round}/history?from=&to=` | `[{ts, value}]`, ascending (off-chain replay) |

### Field rules

- **Scales:** index value and returns at 1e9. USDC at 1e6. Equity and notional in USD at 1e6. `base_size` at 1e8, signed.
- **`change_24h_bps`:** `(value − value_24h_ago) × 10_000 / value_24h_ago`, truncated toward zero. "24 h ago" is the latest history row at or before `last_step_ts − 86_400`. It is `null` when history does not reach that far back.
- **`from` / `to`:** optional and inclusive. `from > to` returns 400.
- **Row limit:** a range with more than 20_000 rows returns 400 ("narrow from/to"). The API never cuts a response short.
- **Nulls:** `start_value` is `null` while a round is open. `final_return` is `null` until it settles.
- **`matched`:** `null` until the round starts.
- **`payout`:** matched payout plus the unmatched refund. It is `null` until the round settles.
- **Pubkeys:** must be base58 and decode to 32 bytes. Anything else returns 400.
- **`deposits`:** number of position rows. **`volume`:** sum of their amounts.
- **`wallets`:** rows in the `wallets` table (the keeper records faucet or deposit wallets).
- **Negative values:** a negative value in a u64 column is a 500 with context. The API never clamps it.

### Combo field rules (Round 3)

- **Writer:** `keeper --submit` mirrors the Feed, ComboRound and ComboPosition accounts (`universe`, `combo_rounds`, `combo_positions`, `combo_presets`, `combo_history` in `schema.sql`).
- **`/universe`:** the weights the keeper posted in its last `post_feed`. `equity` is `null` when the trader was not in the active set at that step; its weights are then 0. `net_exposure_bps` = Σ|w|.
- **`members`:** universe slots, ascending (the round's PDA seed).
- **`name`:** preset name ("Top 10", "Top 5", "Biggest longs", "Biggest shorts"); `null` for a user-made combo.
- **`status`:** `open`, `live` or `settled`. Any other `?status=` value is a 400. `refund_only: true` means full refunds (one side empty at start, or expired).
- **`live_ts` / `live_return`:** last step of the keeper's off-chain replay and its return (1e9). `null` before the round starts and for refund-only rounds. Display only.
- **`final_return`:** 1e9, `null` until settled, `"0"` for refund-only. The on-chain settle is the source of truth.
- **`/combos/{round}/history`:** starts at `(start_ts, "1000000000")` once the round is live. Same `from`/`to` and row-limit rules as index history.
- **`/positions/{owner}`:** `kind` is `"index"` or `"combo"`.
  - **Index rows:** `round` is `null`; `index_id` is set.
  - **Combo rows:** `round` is the ComboRound address; `index_id` is `null`; `round_id` is the round's `start_ts`.
  - **Order:** newest `round_id` first. Ties put index rows first.
- **`/stats`:** `deposits`, `volume` and `settled_rounds` count index and combo rows together.

## Test

```sh
cargo test -p api
```

- 14 integration tests in `tests/endpoints.rs` use an in-memory DB with known rows.
- 6 integration tests in `tests/combos.rs` cover the combo endpoints. They check exact JSON, the status filter and its 400, 404, history ranges, mixed index and combo positions, stats with combo rows, and schema checks.
- Each endpoint has a test for its status code and exact JSON.
- Tests also cover 400, 404, the row limit, CORS and an empty DB.
- One test uses an amount of 2^53 + 1 to prove amounts keep full precision as strings.
- Seed tests: idempotent, other rows kept, totals and matching consistent, every endpoint returns 200.
- 1 unit test covers the demo payout bounds.

## Open issues

- **Web client:** `web/lib/api.ts` decodes `index_id` as a string. Combo rows in `/positions/{owner}` have `index_id: null` and `kind: "combo"`, so the web decoder must branch on `kind`.
- **Frozen members:** `index_members` holds only the current set. Per-round member sets are not stored.
- **Single connection:** one mutex-guarded connection serialises reads. This is fine at hackathon load.
- **Demo in stats:** demo rows count in `/stats`. Run the delete above before going live.
- **Price source:** the API does not read prices. The switchable Pyth source lives in `crates/price-feed`.
