# keeper

## Purpose

- **`--submit` (devnet):** drives Round 3 open combos: one `post_feed` every 60 s, preset combo rounds, start/settle/expire of every combo round, and the SQLite mirror the API reads. The Index-1 flow runs only with `KEEPER_LEGACY_INDEX=1`.
- **`--dry-run`:** the original group-index simulation below (no chain writes).

The dry-run keeper steps the Shadow group indexes every 60 s, on step boundaries:

- **Prices:** `price-feed` (`PRICE_SOURCE`, default `coingecko`).
- **Traders:** the Phoenix mainnet snapshot from `phoenix-reader`.
- **Weights:** one weight vector per trader, then an equal-weight basket per index.
- **Index value:** the program's own `shadow::rules::post_step` on an in-memory copy of the `IndexAccount`. The value is the one the program would store.
- **Output:** rows in the SQLite DB the API reads (`SHADOW_DB`).

Indexes:

| id | name | members |
| --- | --- | --- |
| `top10-size` | Top 10 by open size | `rank_top_by_tracked_open_size` (SOL, BTC, ETH notional) |
| `top10-equity` | Top 10 by equity | `rank_top_by_equity` |

Dry-run: members are ranked once, at the first step of a fresh index, and then stay frozen (also across restarts). Up to 24 live rounds share one index value, and weights apply two steps after they are observed. So a re-rank would change the members of rounds that are already live. Every round therefore runs on the same members from its start to its end.

## Modes

- **`--dry-run` (default):** no chain writes. Rounds are simulated in SQLite with the program's own rules (`open_round`, `post_step` capture, `settle_round`). A round of `ROUND_SECS` opens one period ahead, every `ROUND_EVERY_SECS`.
- **`--submit`:** drives the devnet program (`crates/keeper/src/submit.rs`, `combo.rs`, `chain.rs`) and mirrors it into `SHADOW_DB`. Rows have `source = 'keeper'`. Use a separate DB, e.g. `shadow-devnet.sqlite`.

### `--submit`: open combos (Round 3, always on)

- **Startup checks:** `KEEPER_KEYPAIR` must equal `Config.keeper`. A missing Config or Feed account is an error (create the Feed with `shadow-admin set-universe`). The keeper never calls `set_universe`.
- **Every 60 s step:**
  - **One read:** prices and the Phoenix snapshot, shared by both flows.
  - **post_feed:** weights of every universe trader (`Feed.universe`) at this step's prices, pre-checked with the program's own `shadow::combo::post_feed`, then sent with the keeper key.
  - **Universe trader not in the snapshot:** zero weights (log `missing=N`; API `equity: null`). Unusable weights for a universe trader: `post_feed` is not sent (step failure).
  - **Round calls (`plan_combo_ops`), for every ComboRound account found by `getProgramAccounts` (preset or user-made):** settle when `combo::can_settle` (the feed reached `end_ts`, the ring still holds `start_ts − 2 steps`); start an Open round at or after `start_ts` (one empty side makes it refund-only); expire a Live round that cannot settle when the ring passed or 24 h after `end_ts`.
  - **Send order:** settles, funded starts, expiries, then preset opens, then refund-only starts (one empty side). Anyone can open empty rounds for free, so their starts go last.
  - **Step budget (`COMBO_OPS_BUDGET_SECS` = 40 s after the boundary):** round calls and preset opens stop there. Each call waits for its confirmation, so an unbounded list would delay the next `post_feed`: gap steps (rho = 0) for every Live round, or a passed ring (refund-only). The rest is planned again next step, logged at WARN, and shown as `combo_deferred=N` in the step line. Not a step failure.
  - **Preset opens (`plan_preset_opens`):** for the next two starts (multiples of `ROUND_EVERY_SECS`), so the next round of each preset is open at least one period ahead. A start within 15 s of the cluster clock, or more than 3600 s ahead, is not opened.
  - **Mirror:** universe (after a confirmed `post_feed`), `combo_rounds`, `combo_positions`, `combo_presets`, `combo_history`, `wallets`, and trader rows.
- **Presets** (members are universe slots; the universe is ranked by Σ|w|, slot 0 first):

| Name | Members |
| --- | --- |
| Top 10 | slots 0..10 |
| Top 5 | slots 0..5 |
| Biggest longs | up to 10 slots with the largest net direction `w_sol + w_btc + w_eth > 0` |
| Biggest shorts | up to 10 slots with the most negative net direction |

- **Preset rules:**
  - **Members fixed at open:** from this step's weights (the PDA seed is the members).
  - **Too few:** fewer than 5 longs or shorts means no round for that preset at that start (logged). It is never padded.
  - **Same members:** two presets with the same members share one round. The first name wins; the other is logged as skipped.
  - **Already open:** a user round with the preset's members at that start gets the preset name (no transaction).
  - **Names:** recorded in `combo_presets` right after the open confirms. On restart the keeper reads them, so it never opens a preset twice at one start.
- **Off-chain replay (charts):** `shadow::combo::replay` (the function settle runs) over the Feed ring, for every Live or settled round that is not refund-only and still replayable. It writes `combo_history` from `(start_ts, 1e9)` and `live_ts`/`live_return`.
  - **Check:** for a settled round, a replay that differs from the on-chain `end_value` fails the step.
  - **Ring passed:** the round keeps its last history and live values.
- **Universe owners:** read once per `universe_epoch` from the mainnet trader accounts (`getMultipleAccounts`, verified header). A failure fails the step and leaves the universe rows unchanged.
- **Step OK:** confirmed `post_feed` (and `post_step` with the legacy flow) and no other failure. Rounds and mirrors still run after a failed `post_feed`.
- **Cost (devnet, measured Dec 6):** a ComboRound costs 0.00066435 SOL rent (keeper pays for presets, never closed). 4 presets every 600 s is 576 rounds/day: about 0.38 SOL/day rent plus about 0.013 SOL/day fees. With 300 s rounds it doubles.

### `--submit`: Index 1 (legacy, `KEEPER_LEGACY_INDEX=1`)

- **Off by default.** With `KEEPER_LEGACY_INDEX=1` it runs in the same step, after the shared price and Phoenix read. Trader rows are then written by the index mirror.
- **Demo index:** on-chain id `1`, API id `top10-phoenix`, name "Top 10 Phoenix traders".
  - **Created once** if the Index account is missing: `phoenix-reader` ranks by net directional exposure (`ExposureFilter::DEMO`: equity >= $1,000, sum |w| >= 100 bps, one account per owner). Owners come from one mainnet `getMultipleAccounts`.
  - **Admin only:** creating needs `KEEPER_ADMIN_KEYPAIR` (must equal `Config.admin`). Fewer than 10 ranked traders is an error.
  - **Frozen:** members are read from the Index account every step and never change.
- **Every 60 s step:**
  - **Clock:** waits (at most 10 s, logged) until the cluster clock reaches `step_ts`.
  - **post_step:** prices and the Phoenix snapshot, members' basket weights, a local pre-check with `shadow::rules::post_step`, then the keeper-signed `post_step`.
  - **Rounds** (`plan_round_ops`): settle Live rounds with a captured end value, start Open rounds at or after `start_ts` (captured start value, or an empty side, which `start_round` makes refund-only), expire rounds whose value is missing 24 h after it was due, then open the next two round starts. So the next round is open at least one full period before it starts. A start within 15 s of the cluster clock is skipped.
  - **Mirror:** reads the Index account, the index's Round accounts and all Position accounts (`getProgramAccounts`), and writes `indexes`, `index_members`, `index_history` (the account's 64-entry value ring), `rounds`, `positions` (matched, payout via `rules::claim_amount`), `wallets`, plus `traders`, `trader_positions`, `trader_history` for a confirmed step.
- **Failures:** a step is OK only with a confirmed `post_step` signature and no other failure. Each failed transaction is logged at ERROR with its signature and error (preflight logs include the Anchor error line). Rounds and the mirror still run after a failed `post_step`.
- **Retries:** at most 3 attempts per transaction, only when it did not land (RPC error, expired blockhash). Each retry is logged at WARN. A program rejection is never retried. A late duplicate fails harmlessly (`StepNotAfterLast`, existing Round account, `WrongRoundStatus`).
- **Refund-only rounds:** status `settled`, `final_return` 0, `start_value` NULL when none was captured. The API has no refund-only column.
- **Cost:** a Round account costs about 0.0018 SOL rent (paid by the keeper, never closed). With 15-minute rounds that is about 0.17 SOL per day, plus about 0.007 SOL per day in `post_step` fees.
- **Timing:** `ROUND_SECS` / `ROUND_EVERY_SECS` apply to both flows. In `--submit` they must also fit combos (`ROUND_SECS` in [300, 1200], `ROUND_EVERY_SECS` <= 1800).

## Run

```sh
SHADOW_DB=./shadow.sqlite cargo run -p keeper -- --dry-run
# stop after 3 step attempts (exit 1 if any failed)
cargo run -p keeper -- --dry-run --max-steps 3

# devnet combos (5-minute demo rounds); the Feed must exist (shadow-admin set-universe)
SHADOW_DB=./shadow-devnet.sqlite ROUND_SECS=300 ROUND_EVERY_SECS=300 \
KEEPER_KEYPAIR=~/.config/solana/shadow-devnet-keeper.json \
cargo run -p keeper -- --submit

# also the Index-1 flow (admin key only to create a missing index)
KEEPER_LEGACY_INDEX=1 KEEPER_ADMIN_KEYPAIR=~/.config/solana/shadow-devnet-deployer.json \
SHADOW_DB=./shadow-devnet.sqlite KEEPER_KEYPAIR=~/.config/solana/shadow-devnet-keeper.json \
cargo run -p keeper -- --submit
```

Test deposits and claims (operator tool, any wallet with test USDC):

```sh
cargo run -p keeper --example bet -- deposit --owner <keypair path> --start <round start_ts> --side back --amount 10
cargo run -p keeper --example bet -- claim   --owner <keypair path> --start <round start_ts> --side back
# combo rounds: --round is the ComboRound address (GET /combos)
cargo run -p keeper --example bet -- deposit-combo --owner <keypair path> --round <address> --side back --amount 10
cargo run -p keeper --example bet -- claim-combo   --owner <keypair path> --round <address> --side back
```

Environment:

| key | use |
| --- | --- |
| `PRICE_SOURCE` | `coingecko` (default), `pyth-onchain`, `pyth-hermes` |
| `SOLANA_MAINNET_RPC` | Phoenix accounts; also Pyth accounts unless `PYTH_RPC_URL` is set |
| `SHADOW_DB` | SQLite file (default `./shadow.sqlite`) |
| `ROUND_SECS` | round length, a multiple of 60 (default 600). `--submit` combos: [300, 1200]; index rounds: [300, 86400] |
| `ROUND_EVERY_SECS` | a round starts every N s, a multiple of 60 (default 600). `--submit` combos: at most 1800. Index: must fit the 32 round slots |
| `SOLANA_DEVNET_RPC` | `--submit`: devnet RPC (default `https://api.devnet.solana.com`) |
| `KEEPER_KEYPAIR` | `--submit`: keeper keypair path (required) |
| `KEEPER_ADMIN_KEYPAIR` | `--submit`: admin keypair path, only to create a missing index |
| `KEEPER_LEGACY_INDEX` | `--submit`: `1` also runs the Index-1 flow; `0` or unset: off. Anything else is an error |
| `RUST_LOG` | log filter (default `info`; an invalid value is an error) |

Keypairs are read from paths only; secret bytes are never printed.

Startup fails on an unknown price source, a failing first price read, or DB rows for the same index ids written by another source (for example `demo`). Remove demo rows first: `DELETE FROM indexes WHERE source = 'demo';`.

Rows are written with `source = 'keeper-dry-run'` (dry-run) or `'keeper'` (submit).

## Step behaviour

- **One transaction per step.** A failed step writes nothing and leaves the state unchanged. The next step is then a gap for the program (rho = 0).
- **One log line per step:** prices with age, trader count, and for each index the members, observed, lagged and applied weights, limit, rho and value.
- **Stale prices:** a quote published more than 120 s (`shadow::constants::MAX_PRICE_AGE_SECS`) before `step_ts` fails the step with `StalePrice` (asset, source, age). The startup probe uses the same bound against the clock. The program rejects the same input (`PriceTooOld`). The `STALE` tag in the log line (age > 300 s against the clock) only marks a step written late.
- **Missing member:** a frozen member that left the active trader set counts as zero weights (the log shows `missing=N`).
- **Bad member weight:** fails the step. A bad weight for a non-member only skips that trader.
- **Restart:** value, members and unsettled rounds load from the DB. The weight ring and last prices are not stored, so the first step after a restart is a first step for the program (value unchanged, zero weights for two steps).

## Test

```sh
cargo test -p keeper
cargo clippy -p keeper --all-targets -- -D warnings
```

- `tests/step_loop.rs` (dry-run): fake price, trader and clock sources (no network). Values against an independent `index-math` computation, round open/start/settle, configured round length, member freezing, failed steps, restarts, the API reading the keeper rows.
- `tests/common/mod.rs`: shared fakes. The fake chain runs `shadow::rules` (index) and `shadow::combo` (combos) on host accounts.
- `tests/combo.rs` (`--submit` combos, 12 tests):
  - **Presets:** members, ties, exact size, too few.
  - **Feed weights:** missing count, short universe, more than 20 traders.
  - **Planning:** start/settle/expire for every status, the 24 h rule, two starts ahead, margin, labels, shared members.
  - **Mirror:** rows per status, positions, replay history, an `end_value` mismatch reported.
  - **Full 5-minute flow:** a preset round and a user-made round, opened, started and settled. `end_value` matches an independent `index-math` replay step by step. History, payouts, universe rows and owners (read once) are checked, and the API reads the rows.
  - **Failures:** rejected `post_feed`, legacy plus combos in one step, a round whose ring passed is expired, missing Feed.
  - **Spam (review F1):** 150 empty rounds due inside a Live round, 2 s per confirmation. Every `post_feed` lands within 40 s of its step, the funded round settles on a gap-free replay, the empty rounds start over later steps, and presets keep opening.
- `tests/submit.rs` (`--submit` Index 1, run without combos): a fake chain that runs the program's own `shadow::rules` on host accounts. Round planning (open two ahead, margin, start/settle/expire), index creation (top 10 by net exposure, owner dedup, admin key, too few traders, missing owner), a full 5-minute round with deposits (start after the capturing step, settle after the end step, payouts vs `index-math`), rejected `post_step`, rejected round call, cluster clock behind, bounded retry.

## Devnet run (Dec 6, Round 3)

- **Command:** `SHADOW_DB=shadow-devnet.sqlite ROUND_SECS=300 ROUND_EVERY_SECS=300 KEEPER_KEYPAIR=~/.config/solana/shadow-devnet-keeper.json keeper --submit`, CoinGecko prices.
- **Result:** 13 steps (ts 1796554020..1796554740), 13 confirmed `post_feed`, 0 failures. 16 preset opens, 8 starts, 1 settle. Quote ages 5-95 s.
- **Full round "Top 5" `7AkwR7AvSTx7EsStuKkjELgsfdgUzzwapprYpWFKyewR`:**
  - **Open:** members [0,1,2,3,4], start 1796554200, `5Tr4ZcUFJGe44WRq5qXqeo7QrUCuGqLef3aAwxLtnbBorFFT9H2y8tKoi7XwMTK4b3cv2MPGBCUSMoJ16pWMR2M2`.
  - **Deposits (`bet deposit-combo`):** back 10 USDC (user), fade 15 USDC (house).
  - **Start:** `3RVFnNicBoL2HvyHrBJbqRRB9XTxTefDqyfYwznCDMfok3eUmAS5J2bHacwgkN4oLQrSxBd4JkJU8wrZNSrHodiT`.
  - **Settle:** `oQ4W8SNXD5Dzo8jCuwZ7iCmJydmcsyDEf7tn5xpv9hJzqHiczCYvVLXtDTj4ctvmqE5Svy8E3r7Dk1qY4jRB2BL`, 26,545 CU (5 steps, 5 members), end_value 1001112956.
  - **API:** `final_return` = `live_return` = 1112956. Payouts 10055647 (back) and 14944352 (fade), both claimed.
- **Cost:** keeper 0.783324 → 0.772505 SOL (16 × 0.00066435 rent plus fees).

## Open issues

- **Rounds left open:** after a stop, preset rounds already opened stay Open until the next keeper run starts them (refund-only without deposits). Open or Live rounds block `set_universe` (`active_rounds`).
- **Keeper SOL:** at the 600 s defaults combos cost about 0.40 SOL/day. The keeper had 0.77 SOL on Dec 6, about 2 days.
- **Price age:** CoinGecko quotes reached 95 s against the 120 s rule on Dec 6. A slower quote fails that step's `post_feed` (a gap for every combo).
- **getProgramAccounts:** combo rounds and positions are read in full every step. Fine on devnet today; it grows with every round (rounds are never closed).
- **Funded spam:** the budget keeps `post_feed` on time, but rounds funded on both sides (faucet USDC) still compete with real rounds for the 40 s of calls. Settle is permissionless, so a user can settle their own round.
- **One slow call:** the budget is checked between calls. One call can still take up to the RPC confirm timeout (3 attempts at most).

- `--submit` reads every Round and Position account with `getProgramAccounts` each step (filtered locally by index). Fine on devnet today; it grows with every round.
- Index creation reads mainnet trader accounts for owners once. A restart with an existing index never re-ranks.
- Members never change for an index. Members that leave the active set count as zero weights forever. A fresh top-10 needs a new index (new id, new DB rows). Per-round member sets would need one index path per round (product decision).
- Dry-run rounds have no deposits (`back_total = fade_total = 0`) and are treated as matched. On chain, a round with an empty side settles refund-only at start.
- "Open size" uses SOL, BTC and ETH only. The all-market ranking puts traders with zero tracked exposure on top. This is a product decision.
- Old trader rows stay in `traders` after the trader leaves the active set.
- Pyth BTC/USD and ETH/USD on-chain were 40 min and 9.5 h old on Dec 5 (see `price-feed`). With `PRICE_SOURCE=pyth-onchain` the keeper fails at startup, so `coingecko` is the default since Dec 5.
