# price-feed

## Purpose

- **Switchable** SOL/USD, BTC/USD, ETH/USD price source for Shadow (see PLAN.md "Data sources").
- One trait `PriceSource` and one config value `PRICE_SOURCE`.
- Every source returns `[Quote; 3]` in `[SOL, BTC, ETH]` order.
- `Quote { price_1e8: u64, publish_time: i64, source: &'static str }`. Price scale is 1e8.
- **No automatic fallback** between sources. A failing source returns an error.

## Sources

| `PRICE_SOURCE` | How | Key |
| --- | --- | --- |
| `pyth-onchain` | `getMultipleAccounts` on Solana mainnet RPC, decodes `PriceUpdateV2` | none |
| `pyth-hermes` | `GET {base}/v2/updates/price/latest?ids[]=..&parsed=true`, `Authorization: Bearer` | `PYTH_HERMES_API_KEY` (required) |
| `coingecko` (default) | `/api/v3/simple/price?ids=solana,bitcoin,ethereum&vs_currencies=usd&include_last_updated_at=true` | none |

Other settings:

- `PYTH_RPC_URL`: mainnet RPC for `pyth-onchain`. Default `https://api.mainnet-beta.solana.com`.
- `PYTH_HERMES_URL`: Hermes base URL. Default `https://pyth.dourolabs.app/hermes` (from Pyth docs).
- A setting that is present but blank is an error.

Pyth accounts (shard 0 push-oracle PDAs; a unit test re-derives them):

| Asset | Account | Feed id |
| --- | --- | --- |
| SOL/USD | `7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE` | `ef0d8b6f…b56d` |
| BTC/USD | `4cSM2e6rvbGQUFiJbqytoVMi5GgghSMr8LwVrT9VPSPo` | `e62df6c8…5b43` |
| ETH/USD | `42amVS4KgzR9rA28tkVYqVXjq9Qa8dcZQMbH5EYFX6XC` | `ff61491a…0ace` |

## Checks

- **Pyth:** owner is the receiver program, discriminator, feed id, Full verification only.
- **Pyth:** `price <= 0` is an error; `conf > 0.5%` of price is an error (`ConfidenceTooWide`).
- **Exact conversion:** integer only. An exponent below −8 with non-zero extra digits is `Inexact`, not rounded.
- **CoinGecko:** the JSON number text is parsed as a decimal (`serde_json` `RawValue`). No floats.
- **CoinGecko:** more than 8 fractional digits is `Inexact` unless the extra digits are zero.

## Run

```sh
cargo run -p price-feed --example print_prices            # all sources; Hermes only if the key is set
```

Use in code:

```rust
let source = price_feed::from_env()?;          // AnySource
let quotes = source.latest().await?;           // [Quote; 3]
```

## Test

```sh
cargo test -p price-feed                       # offline, uses fixtures/
cargo test -p price-feed -- --ignored          # live network tests
```

Fixtures:

- `fixtures/pyth_onchain_get_multiple_accounts.json`: real mainnet response, slot 477672675, Dec 5 2026.
- `fixtures/coingecko_simple_price.json`: real response, Dec 5 2026.
- `fixtures/pyth_hermes_latest_synthetic.json`: **hand-written** from the Hermes server schema. No key was available to capture a real one.

## Open issues

- **Stale Pyth on-chain feeds:** on Dec 5 2026 the ETH/USD account was ~7 h old and ~5.8% below CoinGecko. BTC/USD was ~13 min old. SOL/USD was under 1 min old. Shards 1–2 are older still. This crate returns `publish_time` but does **not** reject old prices. The program (`MAX_PRICE_AGE_SECS` = 120 s before `step_ts`) and the keeper (step and startup probe) reject them. Live read at 08:43 UTC Dec 5: BTC 2,600 s and ETH ~9.5 h old, so `coingecko` is the default since Dec 5 (user decision). Set `PRICE_SOURCE=pyth-onchain` to switch back.
- **Hermes is untested live:** no API key. A dummy key returned HTTP 403 "Not entitled ... (invalid API key)", so the bearer header is read by the server.
- **Exactness is strict:** a future Pyth exponent below −8, or a CoinGecko price with more than 8 decimals, fails instead of rounding.
- The live Hermes test fails when `PYTH_HERMES_API_KEY` is not set.
