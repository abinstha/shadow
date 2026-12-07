# index-math

## Purpose

- **Shared math** for the Shadow program and keeper: step return, leverage limit, index step, round return, payout, matching, basket.
- **Design I** from `simulator/sim.rs`: taper 5% + step clip 5%, payout slope k = 2.5 on a pair (5 per side), cap at |r| = 20%.
- **Integers only:** no floats, no allocation, checked arithmetic, `Result<_, MathError>`.
- **no_std:** `#![no_std]` without the default `std` feature. `std` only adds `impl std::error::Error for MathError`.

## How to run and test

```
cargo test -p index-math                                   # all tests
cargo test -p index-math --test conformance -- --nocapture # prints error per path
cargo build -p index-math --no-default-features            # no_std build
cargo clippy -p index-math --all-targets -- -D warnings
```

## Scales

| Quantity | Type | Scale |
| --- | --- | --- |
| Price | `u64` | 1e8 |
| Weight per asset | `i32` | bps, `WEIGHT_ONE` = 10_000 = 1x |
| Index value | `u64` | 1e9, `INDEX_ONE` |
| Return `r`, step return `ρ` | `i64` | 1e9, `RET_ONE` |
| Stake, payout | `u64` | USDC base units |

Constants: `ASSETS = 3` (SOL, BTC, ETH), `STEP_SECS = 60`, `LAG_STEPS = 2`, `MAX_LIVE_ROUNDS = 25`,
`STEP_CLIP = 50_000_000` (5%), `RETURN_CAP = 200_000_000` (20%), `PAYOUT_K = 5`, `MAX_LEVERAGE_BPS = 20_000` (2x).

## Formulas

All divisions are integer divisions. The rounding direction is stated for each one.

### `step_return(p_now, p_next) -> i64`

- `ρ = clamp(trunc((p_next − p_now) × 1e9 / p_now), −STEP_CLIP, +STEP_CLIP)`
- **Rounding:** toward zero.
- **Errors:** `ZeroPrice` if either price is 0.

### `leverage_limit_bps(r) -> u32`

- `L = min(20_000, floor((RETURN_CAP − |r| − 1) × 1e4 × 1e9 / (STEP_CLIP × (1e9 + r))))`
- `L = 0` when `|r| ≥ RETURN_CAP`.
- In real numbers: `L = min(2, (0.20 − |r| − 1e-9) / (0.05 × (1 + r)))`.
- **Margin `− 1`:** one unit of 1e9 makes the bound strict on the grid (see the proof below).
- **Values:** `L(0) = 20_000`, `L(0.10) = 18_181`, `L(−0.15) = 11_764`, `L(0.19) = 1_680`, `L(±0.20) = 0`.

### `combined_limit_bps(live_round_returns) -> u32`

- `L = min(20_000, min_i leverage_limit_bps(r_i))`.
- **Reason:** overlapping hourly 24 h rounds share one index, so the tightest round bounds the weights.
- **Empty slice:** gives 20_000 (the 2x cap; no round constrains the index).
- **Not enforced:** the slice length. `MAX_LIVE_ROUNDS` is for account sizing in the program.

### `scale_to_limit(w, limit_bps)`, `apply_limit(w, r)`, `apply_combined_limit(w, rets)`

- `gross = Σ |w_i|`.
- If `gross ≤ limit`: `w` is unchanged.
- Else: `w_i' = trunc(w_i × limit / gross)`. All weights scale toward zero by one factor.
- **Rounding:** toward zero, so `Σ |w_i'| ≤ limit`.
- `apply_limit(w, r) = scale_to_limit(w, leverage_limit_bps(r))`.
- `apply_combined_limit(w, rets) = scale_to_limit(w, combined_limit_bps(rets))`.

### `step_index(I, w, ρ) -> u64`

- `S = Σ w_i × ρ_i` (scale 1e4 × 1e9).
- `I_next = I + trunc(I × S / (1e4 × 1e9))`.
- **Rounding:** the change rounds toward zero, so `I_next` lies between `I` and the exact value.
- **Errors:** `Overflow` if the result is negative or does not fit `u64`.
- **No clip and no limit inside:** the caller passes `apply_*_limit` weights and `step_return` returns.

### `round_return(start, now) -> i64`

- `r = sign(now − start) × ceil(|now − start| × 1e9 / start)`.
- **Rounding:** away from zero, so `|r|` is never understated.
- **Errors:** `DivByZero` if `start = 0`; `Overflow` if `r` does not fit `i64`.

### `payout(a, side, r) -> u64`

- `rc = clamp(r, −RETURN_CAP, +RETURN_CAP)`.
- Back: `floor(a × (1e9 + 5 × rc) / 1e9)`.
- Fade: `floor(a × (1e9 − 5 × rc) / 1e9)`.
- **Range:** each result is in `[0, 2a]`.
- **Sum:** `Back + Fade` is `2a` or `2a − 1`. The dust stays in the vault.
- **Clamp:** design I saturates at the cap (`long(r) = clamp(0.5 + 2.5 r, 0, 1)` in sim.rs). The limit keeps `|r| < 0.20`, so the clamp is a design rule, not an error path.

### `matched_amount(offset, amount, matched_total) -> u64`

- `clamp(matched_total − offset, 0, amount)`.
- `matched_total = min(back_total, fade_total)`. `offset` is the side total before the deposit.
- The refund is `amount − matched`.
- Over one side, matched amounts sum to `min(matched_total, side_total)`.

### `basket_weights(members) -> Weights`

- `w_a = trunc(Σ_m members[m][a] / n)`.
- **Errors:** `DivByZero` for an empty list.

## Why |r| stays below 20% (proof sketch)

For one live round with start value `I_s`, let `r*` be the exact return `I / I_s − 1`.
Let `r` be `round_return`, so `|r| ≥ |r*|` with the same sign.

1. **Limit monotone:** `L(r)` falls as `|r|` grows, on both sides of 0. So `L(r) ≤ L_exact(r*)`.
2. **One step:** `|r'* − r*| = (1 + r*) × |S| ≤ (1 + r*) × 0.05 × L`.
3. **Margin:** the `− 1` margin and the floor give `(1 + r) × 0.05 × L ≤ 0.20 − |r| − 1e-9`.
4. **Sign cases:** for `r > 0`, `1 + r* ≤ 1 + r`. For `r < 0`, the extra `(r* − r)(1 − 0.05 L)` only moves `r'*` toward 0.
5. **Bound:** so `|r'*| ≤ 0.20 − 1e-9`.
6. **Index rounding:** `step_index` truncates toward the old value, so the new return lies between `r*` and `r'*`.
7. **Return rounding:** `round_return` rounds up to at most `0.20 − 1e-9`, which is on the grid. So `|r| < 0.20` always.

With several live rounds, `combined_limit_bps` is at most each round's limit. So the bound holds per round.

## Tests

- **`tests/unit.rs`:**
  - step_return clips at exactly ±5%; truncation; zero price errors.
  - Limit is 2x at r = 0; known values; monotone shrink; 0 at |r| ≥ 0.20 and at extreme `i64`.
  - combined limit; apply_limit and scale_to_limit; step_index rounding and errors; round_return rounding.
  - payout: r = 0 gives stake; bounds; saturation; 200_000 random (a, r) pairs with `2a − 1 ≤ Back + Fade ≤ 2a`.
  - matched_amount: time priority, exact boundary, empty side; matched amounts sum to the matched total.
  - basket_weights: average, truncation, empty input.
- **`tests/property.rs`:**
  - Strategies: push up, push down, push to the nearest boundary, flip, random.
  - Adversary: each asset ±2x (gross up to 6x before the limit), 2-step lag, ±5% moves (some 5.01% and 9%, cut by the clip).
  - 10_000 steps; 20 seeds with a single round; 10 seeds with overlapping rounds (open every 60 steps, live 1_440 steps).
  - Asserts `|round_return| < 0.20` for every live round at every step.
  - Asserts the adversary reaches `|r| > 0.199`, so the test is not vacuous.
  - `margin_is_needed_for_strict_bound` finds an exact grid point. There, the limit without the margin lands on exactly 0.20.
- **`tests/conformance.rs`** compares with a float port of sim.rs design I (`wlimit`, `ret`, `long`, `short` and the `run_path` update; extended to 3 assets by gross leverage):
  - **Global (independent runs, 1_440 steps):** within 1e-6 for index and payout/stake when the taper does not bind (paths A, B). Observed: 3e-8 to 1.2e-7.
  - **Local (one float step from the integer state):** within 1e-6 on all 5 paths, including taper-bound C, D, E. Observed: up to 1.9e-7.
  - **Limit:** the integer limit equals the float limit floored to bps, or is 1 bps lower, over a sweep of r.

## Open issues

- **Global drift when the taper binds:** independent runs diverge by up to 3.1e-5 (index) and 1.3e-4 of stake (payout) on paths C, D, E.
  - Cause (proven by logging): a ~1e-6 difference in `r` moves the exact limit across a whole-bps floor (e.g. 5037.98 vs 5038.0x).
  - Each flip moves the index by about 5e-6.
  - This is expected from bps quantization of a step function. It is not a rounding bug: the local check is within 1e-6.
- **Local residual 1.9e-7 on path E:** proven to come from the one-unit margin. The exact limit is 4122.000035 bps; the margin floors it to 4121.
- **Random property test is weak against margin removal:** with the `− 1` margin removed, the random property tests still passed. Only the targeted `margin_is_needed_for_strict_bound` failed (checked by mutation).
- **No test fails if `round_return` rounds toward zero:** the proof needs away-from-zero rounding when a round's start value is not `INDEX_ONE`. Only the proof covers this.
- **`MathError` has only the three PLAN variants:** `combined_limit_bps` does not reject more than `MAX_LIVE_ROUNDS` returns.
- **No serialization derives:** `Side` and `MathError` have no borsh or serde derives (no dependencies). The program needs its own instruction types or wrappers.
- **Lag lives in the program:** `LAG_STEPS` is a constant here; the program keeps pending weights per lag slot.
