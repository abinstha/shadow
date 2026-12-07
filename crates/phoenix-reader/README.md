# phoenix-reader

Reads **real Phoenix perps mainnet** trader accounts and turns each active trader into Shadow weights.

## Purpose

- **Data path:** on-chain only, through `phoenix-rise` 0.14.0 account views. The Phoenix HTTP API is not used.
- **Accounts:** GlobalConfig (PDA `["global"]`), PerpAssetMap (address from GlobalConfig), Global Trader Index (GTI) and Active Trader Buffer (ATB). GTI and ATB arenas are PDAs `["global_trader_index" | "active_trader_buffer", u16 LE]`.
- **Consistency:** all data accounts come from one `getMultipleAccounts` call, so they share one slot. The code re-checks arena counts and GlobalConfig references, as the SDK does.
- **Market metadata:** symbols, asset ids, lot decimals, tick size and mark price come from the on-chain PerpAssetMap (115 perp markets). SOL = asset 0, BTC = 1, ETH = 2.
- **Prices for weights are an input.** Shadow's switchable source (`price-feed`, Pyth by default) supplies them. This crate does not choose a source.

## Library API

- `fetch_snapshot(rpc_url) -> Vec<TraderSnapshot>` returns every active (GTI) trader.
- `fetch_full(rpc_url)` returns the raw bytes and the decoded `Snapshot` (markets, spot assets, traders).
- `weights_bps(&trader, prices_1e8) -> [i32; 3]` returns weights in bps, order `[SOL, BTC, ETH]`. The array has the same shape as `index_math::Weights`. There is no dependency on `index-math`.
- `rank_top_by_net_exposure(&traders, prices_1e8, ExposureFilter::DEMO, 10)` is the demo index **"Top 10 Phoenix traders"** (see below).
- `fetch_candidate_authorities(&rpc, &mut traders, prices_1e8, filter)` fills `authority` for every trader that passes the filter. Call it before `rank_top_by_net_exposure`.
- `rank_top_by_open_size`, `rank_top_by_tracked_open_size` and `rank_top_by_equity` take `(&traders, n)`.
- `fetch_authorities(&rpc, &mut traders)` fills `authority` (the wallet). GTI and ATB do not store it.
- `phoenix_mark_prices_1e8(&snapshot)` gives Phoenix mark prices. Use it for demos and tests only. It is not Pyth.

### Equity (quote lots, 1 quote lot = 1e-6 USD)

The formula mirrors the SDK `TraderPortfolioMargin::portfolio_value()` (`phoenix-rise-math`, `portfolio.rs`):

```
equity = GTI quote_lot_collateral
       + Σ uPnL     = base_lots × mark_ticks × tick_size + virtual_quote_lots   (SDK calculate_unrealized_pnl)
       + Σ funding  = −(cumulative_funding_rate − snapshot) × base_lots        (SDK margin.rs)
       + Σ spot     = SDK notional_spot_collateral (undiscounted)
```

- **Mark:** `oracle_price().mark_price.price`. `finalized_mark_price()` is 0 on live markets.
- **Spot deviation:** spot bound to a perp (SOL, cbBTC, wETH, wHYPE) uses that perp's **mark**. The SDK uses the index price, which is not stored on-chain (`last_known_index_price` = 0).
- **Checked:** all arithmetic is checked. Overflow is an error.

### Weights

- **Formula:** `w[a] = exposure[a] / equity × 10_000`, truncated toward zero.
- **Exposure:** signed perp size × `prices_1e8[a]`, plus spot collateral bound to that asset.
- **Spot rule:** native SOL counts as **long SOL**. cbBTC counts as long BTC. wETH counts as long ETH.
- **Ignored:** perps in other markets.
- **Zero cases:** `equity <= 0` gives `[0, 0, 0]`. A zero price is an error.
- **Overflow:** a weight beyond `i32` is an error. It is never clamped.

### "Top 10 Phoenix traders" (net directional exposure)

- **Key:** `Σ |w[a]|` over SOL, BTC, ETH, from `weights_bps` at the given prices. Long and short in one asset net out first.
- **Equity filter:** equity ≥ `min_equity_quote_lots`. Demo: **$1,000**. Without it, a $15 account at 8x would rank 2nd.
- **Near-flat filter:** `Σ|w|` ≥ `min_net_exposure_bps`. Demo: **100 bps** (0.01x). Flat accounts never join.
- **One account per owner:** keyed by `authority`. The owner's account with the larger `Σ|w|` stays.
- **Order:** `Σ|w|` descending, then trader pubkey bytes ascending. Input order does not matter.
- **No silent skip:** a candidate without `authority` is `ReaderError::MissingAuthority`.

## How to run

```sh
# Pass Pyth (or any) prices explicitly, scale 1e8: SOL, BTC, ETH
cargo run -p phoenix-reader --example top_traders -- \
  --price-source fixed --prices 5750000000,4470000000000,140400000000

# Or Phoenix's own mark prices (demo only)
cargo run -p phoenix-reader --example top_traders -- --price-source phoenix-mark \
  [--rank net-exposure|open-size|tracked-open-size|equity] [--top 10] \
  [--min-equity-usd 1000] [--min-net-exposure-bps 100] [--save-fixture DIR] [rpc_url]
```

- **Default rank:** `net-exposure` (the demo index).
- **Basket:** the example prints the equal-weight basket (`index_math::basket_weights`) and the basket after `index_math::apply_limit` at r = 0.
- **Live prices:** `cargo run -p price-feed --example print_prices` prints CoinGecko prices at scale 1e8. Pass them with `--prices`.

- **RPC:** the default is `https://api.mainnet-beta.solana.com`. The `SOLANA_MAINNET_RPC` env var or the positional argument overrides it.
- **No default price source:** a missing `--price-source` is an error.

## How to test

```sh
cargo test -p phoenix-reader                 # offline, uses fixtures/mainnet
cargo test -p phoenix-reader -- --ignored    # live mainnet fetch
```

`fixtures/mainnet` holds the real account bytes from slot 477678441:

- GlobalConfig: 2,560 B
- PerpAssetMap: 1,622,064 B
- GTI[0]: 28,704 B
- ATB[0]: 78,856 B
- 59 trader accounts: every fixture trader with equity ≥ $1,000 (`traders/`, `authorities.csv`)

The public RPC served all of them in one call.

- **Trader accounts:** the first 10 rows of `authorities.csv` come from slot 477678441. The other 49 were read on Dec 5 at a later slot.
- **Why a later slot is safe:** only the authority is used. The account address is the PDA `["trader", authority, …]`, and the test re-checks it. So the authority cannot change.
- **Duplicate owners:** `sp1nLqq…` owns 15 of the 59 accounts (rows 2 and 5, among others).

## Open issues

- **Keeper not wired:** the keeper ranks with `rank_top_by_tracked_open_size` and `rank_top_by_equity` and never fetches authorities. To use the demo index, it must call `fetch_candidate_authorities` and then `rank_top_by_net_exposure`.
- **Small accounts lead:** the net-exposure top 10 is mostly $1k–$25k accounts at 2–10x. Big accounts (for example DUGirck…, $6.4M at 0.5x) rank low.
- **Exposure can exceed the cap:** a member's `Σ|w|` can be 10x. The program's `apply_limit` scales the basket to 2x or less.

- **Pyth wiring:** this crate takes prices as input. The keeper must pass `price-feed` (Pyth) prices. The example only accepts fixed prices or Phoenix mark.
- **Equity pricing:** equity uses Phoenix mark prices, and weights use the input prices. The difference is small but nonzero.
- **LSTs:** JitoSOL and hSOL are oracle-priced, not bound to the SOL perp. They do **not** count as SOL exposure. Nobody held them at the fixture slot.
- **Open size:** `rank_top_by_open_size` counts all 115 markets. The top trader at the fixture slot trades only equities and FX, so its SOL/BTC/ETH weights are 0. Use `rank_top_by_tracked_open_size` for indexes that move.
- **Coverage:** only active (hot, in GTI) traders are covered. Cold traders are not read.
- **Arena limit:** the one-call design limits GTI + ATB arenas + 2 to 100 accounts. Today there is 1 arena of each.
