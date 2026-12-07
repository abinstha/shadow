# shadow (on-chain program)

## Purpose

- **What:** Anchor 1.2.2 program for Shadow. Users **Back** or **Fade** an index of Phoenix traders.
- **Math:** all index and payout math comes from `crates/index-math` (path dependency).
- **Rules:** business rules are plain functions in `src/rules.rs` (index rounds) and `src/combo.rs` (Round 3 open combos). Handlers in `src/lib.rs` call them.
- **Price source:** the program does not care. The keeper posts prices from any `price-feed` source (CoinGecko by default, switchable).

## Program id

- **Devnet:** `7FKuKJfqQEKLg4zGBaj2XL4nfA62Y8pMfsTgZJjLHvuq` in `declare_id!` and `Anchor.toml`.
- Program keypair: `target/deploy/shadow-keypair.json` (git-ignored, local only).

## Accounts (PDAs)

| Account | Seeds | Notes |
| --- | --- | --- |
| Config | `["config"]` | admin, keeper, usdc_mint, vault, paused. Mint authority and vault owner. |
| Test USDC mint | `["usdc_mint"]` | 6 decimals, authority = Config PDA |
| Vault | `["vault"]` | SPL token account, authority = Config PDA |
| Index | `["index", id: u64 LE]` | zero-copy, 2_824 bytes |
| Round | `["round", index, start_ts: i64 LE]` | one round per start_ts per index |
| Position | `["position", round, owner, [side]]` | side byte: Back = 0, Fade = 1 |
| Feed (combos) | `["feed"]` | zero-copy, 9,416 bytes (< 10,240 CPI init limit) |
| ComboRound | `["combo", members (members_len bytes), start_ts: i64 LE]` | borsh |
| ComboPosition | `["combo_position", combo_round, owner, [side]]` | borsh |

- **One position per side:** a wallet has at most one Back and one Fade position per round.

## Instructions

- `init_config(keeper)`: creates Config, mint and vault. The payer becomes admin.
- `faucet(amount)`: mints 1..=1,000 USDC to any token account of the test mint.
- `create_index(id, members)`: admin only. `members` ≤ 10, informational.
- `open_round(start_ts, duration_secs: u32)`: keeper only. Step-aligned start, in the future, after the last step. `duration_secs` is a multiple of 60 in `[300, 86_400]` (error `RoundDuration`). `end_ts = start_ts + duration_secs`.
- `deposit(side, amount)`: before `start_ts` only. Blocked by pause. Records `offset`.
- `post_step(step_ts, observed_weights, prices, publish_times)`: keeper only. Blocked by pause.
- `start_round`: permissionless. Sets `matched_total = min(back, fade)` and the start value.
- `settle_round`: permissionless. Sets end value and `final_return`.
- `expire_round`: permissionless, not blocked by pause. Exit path when `post_step` stops. See below.
- `claim`: owner signs. Pays matched payout + refund. One claim per position.
- `pause(paused)`: admin only.

## Step rules (`rules::post_step`)

- **Checks:** `step_ts` step-aligned, `> last_step_ts`, `<= now`. Prices > 0. `publish_time` non-decreasing per asset, `<= now`, and `>= step_ts - MAX_PRICE_AGE_SECS` (120 s, error `PriceTooOld`).
- **Numbering:** step k is the post at `t_k`. It moves the index over `(t_{k-1}, t_k]`.
- **Lag:** weights observed at step k apply at step k + 2. A ring of 3 slots keeps them.
- **Missing observation:** if no step was posted at `t_k - 120 s`, the applied weights are zero. The event reports this.
- **Gap:** if `step_ts > last + 60`, rho = 0 and the value does not change. The first step only records prices.
- **Limit:** `apply_combined_limit` over rounds live during the move: start captured at or before the last step, `end_ts >= step_ts`.
- **Value ring:** the last 64 `(ts, value)` pairs, for clients.

## Round length (changed Dec 5)

- **Argument:** `open_round` takes `duration_secs` (5 min to 24 h, whole minutes). Short rounds let a judge see deposit, settle and claim in one sitting.
- **Constants:** `MIN_ROUND_SECS = 300`, `MAX_ROUND_SECS = 86_400`. `ROUND_SECS` (24 h) remains for `rules::register_round`.
- **`rules::register_round(index, start_ts, now)`:** shortcut: a 24 h wrapper over `rules::open_round`, kept so the keeper dry-run compiles. Permanent fix: the keeper calls `open_round` with its duration.
- **Layout:** no account layout changed. `Round.end_ts` and `RoundSlot.end_ts` already stored the end. The IDL gained one `open_round` arg and error 6030 `RoundDuration` (appended; codes 6000-6029 keep their numbers).
- **Round PDA:** still `["round", index, start_ts]`. Two rounds of different length cannot share a `start_ts` on one index (`RoundExists`).
- **Slots with short rounds:** a round holds a slot from `open_round` until `start_round` (refund-only), `settle_round` or `expire_round`. Ended-but-unsettled rounds keep their slot and do not enter the live limit (`end_ts < step_ts`). With 5-min rounds opened every 5 min and settled on time, at most 3 slots are in use. If 32 slots are held, `open_round` fails with `RoundSlotsFull` until a settle frees one. The keeper must call `start_round` and `settle_round` on every round, including empty ones.

## Round 3: open combos (Dec 6)

Users pick 5..=10 traders from a 20-trader **universe** and Back or Fade the equal-weight basket.
One shared **Feed** serves every combo. Each combo round settles by **on-chain replay**.
The Index-1 flow above is unchanged (no layout of Config, Index, Round or Position changed).

### Instructions

- `init_feed`: admin only. Creates the Feed PDA.
- `set_universe(traders: Vec<Pubkey>)`: admin only. 5..=20 distinct, non-default traders (`UniverseSize`). Refused while `active_rounds > 0` (`ComboRoundsActive`). Clears the ring; increments `universe_epoch`.
- `post_feed(step_ts, prices, publish_times, weights: [[i32; 3]; 20])`: keeper only, blocked by pause. Same input rules as `post_step` (step-aligned, after the last, not after the clock, price age ≤ 120 s, publish times non-decreasing).
- `open_combo_round(members: Vec<u8>, start_ts, duration_secs)`: anyone, payer pays rent, blocked by pause. Members strictly increasing, 5..=10, each < `universe_len` (`ComboMembers`). Duration a multiple of 60 in [300, 1200] (`ComboDuration`). Start step-aligned, in the future, at most 3,600 s ahead (`ComboStartTooFar`).
- `deposit_combo(side, amount)`: before `start_ts`, blocked by pause. One position per wallet per side.
- `start_combo_round`: anyone, at or after `start_ts`. `matched_total = min(back, fade)`. One side empty: refund-only.
- `settle_combo_round`: anyone, after `end_ts`, once `feed.last_ts >= end_ts` (`FeedNotReached`). Replays the round (below). `FeedRingPassed` when the ring no longer holds `start_ts − 2 steps`.
- `expire_combo_round`: anyone, not blocked by pause. Full refunds when the ring passed, or 24 h after `end_ts` when the feed never reached `end_ts`. Refused while settle would succeed (`ComboCanSettle`).
- `claim_combo`: owner signs. Same payout and refund rules as `claim`; same `paid_out` guard.

### Replay (`combo::replay`)

For each step `t` in `(start_ts, end_ts]`:
- **Basket:** `basket_weights` of the members' weights observed at `t − 2 steps`. Missing entry: zero weights.
- **Limit:** `apply_limit(basket, r)`, `r` = this round's return so far. Every round starts at `INDEX_ONE`.
- **Rho:** `step_return` of prices at `t − 1 step` and `t`. Either entry missing: gap, rho = 0.
- **Value:** `step_index(value, limited, rho)`. Final return = `round_return(INDEX_ONE, value)`.
- **Ring lookup:** slot `(ts / 60) % 32`. An entry counts only if its `ts` matches.

### Rules that close gaps in the plan text

- **`active_rounds`:** counts Open and Live combo rounds. Open adds 1; refund-only start, settle and expire subtract 1. `set_universe` needs 0.
- **Lead bound:** anyone can open a round, so an unbounded `start_ts` would block `set_universe` for ever. 3,600 s caps that.
- **Feed reached `end_ts`:** without this check, a step the keeper has not posted yet would count as a gap.
- **Settle window:** the ring must still hold `start_ts − 2 steps`. For a 20-min round, settle within about 9 min after `end_ts`. For a 5-min round, about 24 min. The keeper must settle promptly; after that only expiry (full refunds) applies.
- **Stack:** the 9.4 KB Feed is never built on the 4 KB BPF stack. `init_feed` sets only the bump; `set_universe` clears the ring entry by entry.

### Compute units

| Instruction | CU | Source |
| --- | --- | --- |
| `settle_combo_round` (20 steps, 10 members) | 76,098 | LiteSVM, `--arch v1` build |
| `post_feed` | 9,209 | LiteSVM |
| `open_combo_round` | 15,648 | LiteSVM |
| `deposit_combo` | 24,018 | LiteSVM |
| `claim_combo` | 19,423 | LiteSVM |
| `init_feed` | 11,002 (LiteSVM 11,032) | devnet, deployed v3 build |
| `set_universe` (20) | 11,184 (LiteSVM 11,203) | devnet, deployed v3 build |

- **Cross-check:** the two instructions run on both agree within 0.3%. Settle on v3 is not measured directly (LiteSVM 0.10 does not load v3; see shadow-client README).

## Design choices that differ from the task text

- **Round start/end values:** `post_step` captures them in the index's round slots when it reaches `start_ts` and `end_ts`.
  - Why: the limit includes a round from its first step, even if `start_round` comes late.
  - Why: `settle_round` works after the 64-entry ring has moved on.
  - Gap rule makes this exact: the value is constant across a gap.
- **Round slots:** 32, not `MAX_LIVE_ROUNDS` (25). Slots also hold opened-not-started and ended-not-settled rounds.
- **Refund-only:** `start_round` with an empty side settles at once (`refund_only = true`) and frees the slot.
- **Expiry (exit path):** if `post_step` stops (keeper lost, down, or pause left on), `expire_round` makes the round refund-only.
  - Open round: allowed when the start value is still missing `EXPIRE_AFTER_SECS` (24 h) after `start_ts`.
  - Live round: allowed when the end value is still missing 24 h after `end_ts`.
  - Refused (`ValueCaptured`) when `post_step` captured the value: the normal path must be used.
  - Every position then claims its full deposit. The round slot is freed.
- **Payout guard:** `round.paid_out` tracks claims. A claim that would exceed `back_total + fade_total` fails.

## How to run

- `export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"` (Solana CLI 4.4.2, Anchor CLI 1.2.2).
- `anchor build` writes `target/deploy/shadow.so`, `target/idl/shadow.json`, `target/types/shadow.ts`.
- Upgrade: `solana program deploy target/deploy/shadow.so --program-id target/deploy/shadow-keypair.json --url devnet` (upgrade authority = deployer).
- Operator CLI: `crates/shadow-client` (`shadow-admin`).

## Devnet state (Dec 5)

- **Upgrade with `duration_secs`:** signature `X89cjG8PoYjF6sZTeZrCYpirTYfmtCaNG3ScdkNF5sPioZwXwUN8yyLUVYd1SZN9y2PPp6n83ouZ2s1QeJnnpdJ`, slot 529698386. On-chain bytes sha256 = local `shadow.so` sha256 (`5de96191...`).
- **`init_config`:** signature `47hB79JzuPHR41yk79wKPpbojMrddqM1K8czioNt63KE71HYnbn232U43eDzWRcQRGgoQjKAGv3RM4X4wdNdmLzz`.
  - Config PDA `3AouJXiiYYQCkaAi4qVnBV7oi9HTovyGu67TSzFgrEVi`. Admin = deployer, keeper = `3gzoQYWmyzLDPCKhNseCSVVFiQsTz673tz5iXLZSDnu5`.
  - Test USDC mint `12z29etHUW2K4evw8GtGB3Br352qQRF48SR33xzKLs7Q`, vault `8QfJEVypiLjqfiv4wfvnCZC5cmtoweoKCybxH3NnKQ51`.
- **Indexes:** Index 1 exists (devnet e2e passed, `scripts/e2e-devnet.sh`).

## Devnet state (Dec 6, Round 3)

- **Upgrade with open combos:** signature `4kJEX5cAu9StcxbzsWyLYLrreDJfKw6biiByzh64RR7WRCfWLjs5FnRFufzePFbZyEKuzucCx5Be8bD5M8hWdtjj`, slot 530072123. Program data auto-extended from 317,344 to 433,256 bytes. On-chain bytes sha256 = local `shadow.so` sha256 (`057e5cbe...`).
- **`init_feed` + `set_universe`:** signature `3HaxmjR8ERJR1VZh9jfbGVr7oDtTLeSWzSH2CTfZZuCwfvwAr31FHGaU4sT6SSZvcs2B96hmz7FqEWseBacqv5Js`. Feed PDA `J2qupHiWHNoBET2WpMSXwSuprgwJ1Sv4JNPU9TB8m5Rt`, universe_len 20, epoch 1.
- **Universe:** top 20 by net exposure (`ExposureFilter::DEMO`, one per owner) at CoinGecko prices. List: `shadow-admin show-combos`.
- **Index 1:** still decodes after the upgrade (`shadow-admin show`).

## How to test

- `cargo test -p shadow` runs 29 host tests in `tests/rules.rs` and 20 in `tests/combo.rs`.
- **Combo tests:** replay vs an independent index-math calculation (400 random paths with skips and >5% jumps), lag 2 steps, gap rho 0 and missing weights, per-round limit keeps |r| < 0.20 (300 adversarial paths), members 5..=10 distinct sorted < universe_len, open time rules, deposit after start, settle needs the feed at end_ts, ring passed then expire refunds fully, 24 h expiry, claims and double claim, conservation (1,000 random rounds), set_universe refused while Open or Live, set_universe clears the ring, post_feed keeper-only and pause, price-age rules, Feed size.
- **Combo mutation check (Dec 6):** 16 of 16 mutants caught (lag 1 step, stale price over a gap, no limit, limit at r = 0, unsorted members, member = universe_len, deposit at start_ts, no ring check, set_universe while active, no keeper check, no price age, settle before end step, expire while settleable, ring kept on set_universe, no double-claim check, no lead bound).
- **Covered:** keeper/admin checks, pause, faucet cap, input checks, lag, gap, live-round limit, adversarial cap, deposit window, price age bound, round duration bounds, 5-minute round flow, slot reuse with short rounds (120 rounds), ended-unsettled rounds holding slots, full round flow, refund-only, expiry of stalled rounds, double claim, conservation (2,000 random rounds), account sizes.
- **Mutation check (manual):** five mutants were each caught by a test (lag 1 step, no gap rule, no live limit, no double-claim check, deposit at start_ts). Dec 5: three duration mutants were caught too (no multiple-of-60 check, fixed 24 h end, no bounds).

## Open issues

- **Combo flow not yet run on devnet:** Feed and universe exist; no `post_feed`, combo round, settle or claim on chain yet. The keeper must post the feed.
- **`set_universe` can be delayed by anyone:** any wallet can open a combo round (1 h lead max, 20 min max length), which blocks `set_universe` until it settles or expires.
- **Late settle voids a combo round:** if nobody settles within the ring window, only expiry (full refunds) applies.

- **No round run on devnet yet:** deployed and `init_config` + `faucet` ran. `create_index`, `open_round`, `deposit`, `post_step`, `start_round`, `settle_round`, `claim` are not yet exercised on chain. No compute-unit measurement yet.
- **`init_config` front-running:** closed on devnet (Config exists, admin = deployer).
- **No admin setters:** keeper key, admin and index members cannot change after creation. A lost keeper key stops the index; deposits come back through `expire_round` after 24 h.
- **Expiry is a void option:** if the keeper is down at `end_ts` for 24 h, any party can void a live round (full refunds).
- **Faucet:** no cooldown or per-wallet total; pause does not stop it.
- **Validator clock:** `post_step` fails while the cluster clock is behind `step_ts`. The keeper must retry.
