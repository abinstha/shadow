# Shadow: build plan

Hackathon: Solana "Perps and Prediction Markets", main track.
Deadline: **Tue Dec 8 2026, 4:00 pm ET**. Target submit: 12:00 ET.
Rule: all code is written during the hackathon. No code, data or keys from any employer.

## Product

- Users **Back** (long) or **Fade** (short) an index of Phoenix perp traders' positions.
- Default markets: **group indexes** ("Top 10 by open size", "Top 10 by equity"). Members freeze at round start.
- Single-trader pages are **view-only** (no betting).
- Round length is an `open_round` argument: **5 minutes to 24 hours**, whole minutes. Demo rounds are short so a judge sees deposit -> settle -> claim in one sitting.
- Money: **devnet test USDC** (6 decimals) from a program faucet. Data: **real Phoenix mainnet** accounts.

## Index and payout math (design I)

Fixed point, integers only, no floats in `index-math` or the program.

| Quantity | Type | Scale |
| --- | --- | --- |
| Price | `u64` | 1e8 (source price converted to exponent −8) |
| Weight per asset | `i32` | basis points, 10_000 = 1x |
| Index value | `u64` | 1e9; every round starts at 1_000_000_000 |
| Return `r`, step return `ρ` | `i64` | 1e9 (50_000_000 = 5%) |
| Stake, payout | `u64` | USDC base units (1e6) |

Assets: `[SOL, BTC, ETH]` in that order (`ASSETS = 3`).

- **Step:** 60 seconds (`STEP_SECS = 60`).
- **Lag:** weights observed at step k apply from step k+2 (`LAG_STEPS = 2`).
- **Step return:** `ρ = clamp(P_next / P_now − 1, −5%, +5%)`.
- **Leverage limit:** `Σ|w| ≤ min(2x, (0.20 − |r|) / (0.05 × (1 + r)))`. If over, scale all weights toward zero.
- **Index:** `I_next = I × (1 + Σ w × ρ)`. No fees, no funding inside the index.
- **Round return:** `r = I / I_start − 1`. The limit keeps `|r| < 0.20`.
- **Payout for matched stake a:** Back gets `a × (1 + 5r)`, Fade gets `a × (1 − 5r)`. Range `[0, 2a]`.
- **Matching:** deposits before round start. `matched_total = min(back_total, fade_total)`. Each position records `offset` = side total before its deposit. Its matched amount is `clamp(matched_total − offset, 0, amount)`. The rest is refunded.
- **Basket:** equal-weight average of member weight vectors.

### `index-math` public API (contract shared by program and keeper)

`#![no_std]`-compatible, no allocation in the core functions, checked arithmetic, `Result<_, MathError>`.

```rust
pub const ASSETS: usize = 3;
pub const STEP_SECS: i64 = 60;
pub const LAG_STEPS: u64 = 2;
pub const INDEX_ONE: u64 = 1_000_000_000;
pub const RET_ONE: i64 = 1_000_000_000;
pub const WEIGHT_ONE: i32 = 10_000;

pub type Weights = [i32; ASSETS];
pub enum Side { Back, Fade }
pub enum MathError { Overflow, ZeroPrice, DivByZero }

pub fn step_return(p_now: u64, p_next: u64) -> Result<i64, MathError>;          // clipped ±5%
pub fn leverage_limit_bps(r: i64) -> Result<u32, MathError>;                    // ≤ 20_000
pub fn apply_limit(w: Weights, r: i64) -> Result<Weights, MathError>;           // scale toward zero
pub fn step_index(index: u64, w: Weights, rho: [i64; ASSETS]) -> Result<u64, MathError>;
pub fn round_return(start: u64, now: u64) -> Result<i64, MathError>;
pub fn payout(stake: u64, side: Side, r: i64) -> Result<u64, MathError>;        // in [0, 2*stake]
pub fn matched_amount(offset: u64, amount: u64, matched_total: u64) -> u64;
pub fn basket_weights(members: &[Weights]) -> Result<Weights, MathError>;
```

## Layout

```
solana-hackathon/
├── programs/shadow/      on-chain program (Anchor 1.2.2)
├── crates/index-math/    shared math (above)
├── crates/phoenix-reader/ Phoenix mainnet trader accounts → weights
├── crates/price-feed/    switchable prices: coingecko (default), pyth-onchain, pyth-hermes
├── crates/keeper/        posts steps, opens and settles rounds
├── crates/api/           axum + SQLite read API
├── crates/shadow-client/ PDAs, instruction builders, decoders, shadow-admin CLI
├── web/                  Next.js frontend
├── simulator/            attack simulator and results
├── tests/  scripts/  docs/
```

## On-chain program

Accounts:
- **Config:** admin, keeper, usdc_mint, paused.
- **Index:** id, members (≤ 10 trader pubkeys), current weights, pending weights per lag slot, last prices, value, last step.
- **Round:** index, start_ts, end_ts (= start_ts + duration_secs), start_value, back_total, fade_total, matched_total, final_return, status (Open, Live, Settled).
- **Position:** owner, round, side, amount, offset, claimed.
- **Vault:** test-USDC token account owned by a program PDA.

Instructions: `init_config`, `faucet`, `create_index`, `open_round(start_ts, duration_secs)`, `deposit(side, amount)`, `start_round`, `post_step(step_ts, weights, prices, publish_times)` (keeper only; program enforces clip, lag, limit and price age), `settle_round`, `expire_round`, `claim`, `pause`.

- **`open_round(start_ts: i64, duration_secs: u32)`:** keeper only. `start_ts` step-aligned, in the future, after the last step. `duration_secs` a multiple of 60 in `[300, 86_400]` (error `RoundDuration`). `end_ts = start_ts + duration_secs`.
- **Price age rule:** `post_step` rejects a price with `publish_time < step_ts - 120 s` (`MAX_PRICE_AGE_SECS`, error `PriceTooOld`), a `publish_time` in the future, or one older than the asset's last.
- **`expire_round`:** permissionless exit path, not blocked by pause. If `post_step` never captured the start value 24 h after `start_ts` (Open round) or the end value 24 h after `end_ts` (Live round), the round becomes refund-only. Refused when the value was captured.
- **Round slots:** 32 per index. A round holds one from `open_round` until `start_round` (refund-only), `settle_round` or `expire_round`. The keeper must start and settle every round.
- **Devnet (Dec 5):** program `7FKuKJfqQEKLg4zGBaj2XL4nfA62Y8pMfsTgZJjLHvuq`, Config `3AouJXiiYYQCkaAi4qVnBV7oi9HTovyGu67TSzFgrEVi`, test USDC mint `12z29etHUW2K4evw8GtGB3Br352qQRF48SR33xzKLs7Q`. Client and operator CLI: `crates/shadow-client` (`shadow-admin`).

Trust point (disclosed): the keeper posts weights and prices. Permanent fix: on-chain Phoenix reads and Pyth verification.

## Data sources

- Phoenix SDK `Ellipsis-Labs/rise-public` (MIT): `phoenix-rise` 0.14.0. Active traders live in the **Global Trader Index** and **Active Trader Buffer** accounts (`rust/accounts/src/global_trader_index.rs`, `active_trader_buffer.rs`).
- Prices for SOL/USD, BTC/USD, ETH/USD come from a **switchable** source in `price-feed`:
  - `pyth-onchain`: read Pyth price feed accounts on Solana mainnet over RPC. No API key. On Dec 5 its BTC and ETH accounts were 46 min and 9.6 h old, so it fails the 120 s age rule.
  - `pyth-hermes`: Pyth Hermes HTTP. Needs an API key (an unauthenticated call returned HTTP 401 on Dec 5).
  - `coingecko` (**default**): CoinGecko simple price API. No key; ~20–30 s old prices; `last_updated_at` per asset.
- **Default is `coingecko`**: the only source that passes the 120 s age rule without a key. It needs network access to api.coingecko.com.
- One trait (`PriceSource`), one config value (`PRICE_SOURCE`). The keeper fails at startup on an unknown or failing source. **No silent fallback** between sources.
- Every source returns, per asset: price at scale 1e8, its publish time, and its source name.

## Day plan

| Day | Program | Keeper and API | Frontend and pitch |
| --- | --- | --- | --- |
| Fri Dec 5 | `index-math` + tests; program code | Phoenix read test; Pyth test | App shell, wallet, faucet |
| Sat Dec 6 | Devnet deploy by noon | Keeper live; hourly rounds; API | List, chart, Back/Fade |
| Sat evening | **Checkpoint: one round opened, stepped, settled, claimed on devnet** | | |
| Sun Dec 7 | Fixes, freeze | Monitoring, stats | Claim, attack lab, videos |
| Mon Dec 8 | Buffer | Buffer | README, submit by 12:00 ET |

## Open-source components (disclose in submission)

Phoenix Rise SDK (MIT), Anchor, Pyth, Next.js, Solana wallet adapter, lightweight-charts.

## Round 3: open combos (option A, chosen Dec 6)

Users pick their own group of 5–10 traders (a **combo**) and Back or Fade it.
One shared **feed** serves every combo; each combo round settles by **on-chain replay**.
The existing index flow (Index 1) stays in the program unchanged.

### Feed account (PDA `["feed"]`, zero-copy, < 10 KB)
- `universe: [Pubkey; 20]` + `universe_len`: Phoenix traders users may pick. One account per owner, built off-chain by the keeper from `rank_top_by_net_exposure` (disclosed trust point).
- `set_universe(traders)`: admin only; allowed only when no combo round is Open or Live.
- Ring of `FEED_STEPS = 32` entries: `ts`, `prices [u64; 3]` (1e8), `weights [[i32; 3]; 20]` (bps, per universe trader, observed at `ts`).
- `post_feed(step_ts, prices, publish_times, weights)`: keeper only. Same rules as `post_step`: step-aligned, `step_ts > last`, not after the cluster clock, price age ≤ 120 s, publish times non-decreasing.

### Combo round (PDA `["combo", members_sorted_bytes, start_ts_le]`)
- `members: [u8; 10]` universe indexes + `members_len` (5..=10, distinct, < universe_len). Sorted, so the same combo and start time is the same round.
- `open_combo_round(members, start_ts, duration_secs)`: **anyone**; payer pays rent. `start_ts` step-aligned and in the future; `duration_secs` multiple of 60 in [300, 1200].
- `deposit_combo(side, amount)`: before `start_ts`; one position per wallet per side; same `offset` matching rule as index rounds.
- `start_combo_round`: anyone, after `start_ts`; sets `matched_total = min(back, fade)`; one side empty → refund-only.
- `settle_combo_round`: anyone, after `end_ts`. Replays every step `t` in `(start_ts, end_ts]` from the feed ring:
  - basket weights = equal average of the members' weights observed at `t − 2 steps` (missing entry → zero weights);
  - limit with `leverage_limit_bps(r)` of **this round's** return so far (each round starts at `INDEX_ONE`);
  - `ρ` from prices at `t − 1 step` and `t` (missing entry → gap → `ρ = 0`), clipped ±5%;
  - fails with a clear error if the ring no longer holds `start_ts − 2 steps`; then only `expire_combo_round` applies.
- `expire_combo_round`: anyone; full refund when the round cannot settle (ring passed, or 24 h after `end_ts`).
- `claim_combo`: same payout and refund rules as `claim` (index-math `payout`).

### Contract corrections (Dec 6, program built and deployed)
What changed against the text above, and why:
- **`init_feed` added:** admin only, creates the Feed PDA (9,416 bytes). `shadow-admin set-universe` sends it in the same transaction when the feed is missing.
- **Feed header:** also holds `universe_epoch` (incremented by `set_universe`), `last_ts`, `last_publish_times` and `active_rounds` (Open or Live combo rounds; `set_universe` needs 0).
- **`set_universe`:** needs 5..=20 distinct, non-default traders (`UniverseSize`). It clears the ring, so no round replays the old universe's weights.
- **`open_combo_round`:** `start_ts <= now + 3600 s` (`COMBO_MAX_LEAD_SECS`, error `ComboStartTooFar`). Why: anyone can open a round, and an unbounded start would block `set_universe` for ever. Blocked by pause, like `deposit_combo` and `post_feed`.
- **Round PDA seed:** `members` is the `members_len` bytes (5..=10), not a padded 10-byte array. The round stores `universe_epoch` and `opener`.
- **Positions:** a separate `ComboPosition` account, PDA `["combo_position", round, owner, [side]]`, so clients tell combo and index positions apart by discriminator.
- **`settle_combo_round`:** also needs `feed.last_ts >= end_ts` (error `FeedNotReached`). Why: a step the keeper has not posted yet would otherwise count as a gap.
- **Ring rule:** kept as written (`start_ts − 2 steps` must be in the ring, error `FeedRingPassed`). The first step uses weights at `start_ts − 1 step`, so this is one step stricter than needed. Settle window after `end_ts`: about 9 min for a 20-min round (until the feed passes `start_ts + 29 steps`).
- **`expire_combo_round`:** refused while settle would succeed (`ComboCanSettle`). The 24 h rule applies only when the feed never reached `end_ts`.
- **Measured:** settle of a 20-step, 10-member round uses 76,098 CU (LiteSVM, `--arch v1` build); the default 200,000 CU budget is enough.

### Keeper
- Admin step once: `set_universe` with the top 20 by net exposure (one per owner).
- Every 60 s: one `post_feed` with all 20 traders' weights and the prices.
- Opens rounds for **preset combos** every period so there is always something to bet on: "Top 10", "Top 5", "Biggest longs", "Biggest shorts".
- Starts and settles every combo round promptly (any user's combo too), and expires the ones that cannot settle.
- Index 1 flow stays available behind `KEEPER_LEGACY_INDEX=1` (default off).

### API additions (read-only, JSON, amounts as base-unit strings)
- `GET /universe` → `[{slot, pubkey, authority, equity, weights_bps:[sol,btc,eth], net_exposure_bps}]`
- `GET /combos?status=open|live|settled` → `[{round, members:[slot], name, start_ts, end_ts, status, back_total, fade_total, matched_total, live_return, final_return}]`
- `GET /combos/{round}` and `GET /combos/{round}/history` → `[{ts, value}]` (off-chain replay by the keeper for display; on-chain settle is the source of truth)
- `GET /positions/{owner}` also lists combo positions (`kind: "index" | "combo"`).
