# Shadow

**Bet on traders, not tokens.** Back or Fade a group of top Phoenix perp traders in 5-minute rounds on Solana.

- **Live app:** https://shadow-delta-fawn.vercel.app (Solana devnet, test USDC from a built-in faucet)
- **Program (devnet):** [`AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS`](https://explorer.solana.com/address/AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS?cluster=devnet)
- **Hackathon:** Solana "Perps and Prediction Markets", main track

The money is test USDC. The trader data is real: positions are read from Phoenix mainnet accounts every minute.

## How it works

1. **Pick a combo.** Choose 5 to 10 traders from a universe of the top 20 Phoenix traders (ranked by net directional exposure, one account per owner), or take a preset: Top 10, Top 5, Biggest longs, Biggest shorts.
2. **Back or Fade.** Back if you think the group's positions will gain, Fade if you think they will lose. Deposits close when the round starts.
3. **The index moves.** Every 60 s the keeper posts each trader's SOL/BTC/ETH weights and the prices. The combo's value moves with the equal-weight basket of its members' positions. Profit and loss is ignored: only position sizes and price moves count.
4. **Settle by replay.** After the round ends, anyone can call `settle_combo_round`. The program replays every step from the on-chain feed and computes the final return `r`.
5. **Claim.** Matched stake `a` pays `a × (1 + 5r)` on Back and `a × (1 − 5r)` on Fade, so each side gets 0 to 2× its stake. Unmatched stake is refunded. The most you can lose is your stake.

**Matching:** `matched = min(back_total, fade_total)`, filled in deposit order. A house bot tops up the thinner side just before the start, so a lone bet still gets a counterparty (see [disclosures](#disclosures)).

## Why it can't be gamed

A trader who knows people are betting on them could try to move their own combo. The rules make that hard:

- **Positions count two steps late.** Weights observed at minute k apply from minute k + 2.
- **Price moves are capped** at ±5% per step.
- **Leverage tapers** as the round's return grows, so `|r|` stays below 20% (proof sketch in [`crates/index-math`](crates/index-math/README.md)).
- **5 different owners minimum** per combo, so no single account dominates.
- **Anyone can end a stuck round.** If the keeper stops, `expire_combo_round` refunds everyone in full.

The payout design was picked by an attack search in [`simulator/sim.rs`](simulator/sim.rs): dynamic programming finds the best zero-skill manipulation policy for each candidate design, then Monte Carlo and real 1-minute price days measure its edge. The shipped design ("I": 5% taper plus 5% step clip) brings that edge to about zero. The `/why` page in the app shows the chart.

## Architecture

```
Phoenix mainnet ──► phoenix-reader ──┐
CoinGecko / Pyth ─► price-feed ──────┤
                                     ▼
                                  keeper ── post_feed, open/start/settle ──► shadow program (devnet)
                                     │                                         ▲        ▲
                              SQLite mirror                         deposit/claim   deposit on
                                     ▼                                         │   thin side
                                    api ──────────────► web (Next.js) ─────────┘        │
                                                                              house-bot ┘
```

All index and payout math lives in one integer-only, `no_std` crate (`index-math`). The program, the keeper and the off-chain replay all call it, so the chart the app shows and the on-chain settle cannot disagree.

| Path | What | Docs |
| --- | --- | --- |
| `programs/shadow` | Anchor 1.2.2 program: feed, combo rounds, deposits, settle by replay, claims | [README](programs/shadow/README.md) |
| `crates/index-math` | Fixed-point math: step return, leverage limit, index step, payout, matching | [README](crates/index-math/README.md) |
| `crates/phoenix-reader` | Reads Phoenix mainnet trader accounts and turns them into weights | [README](crates/phoenix-reader/README.md) |
| `crates/price-feed` | Switchable SOL/BTC/ETH prices: CoinGecko (default), Pyth on-chain, Pyth Hermes | [README](crates/price-feed/README.md) |
| `crates/keeper` | Posts the feed every 60 s, opens preset rounds, starts and settles every round, mirrors chain state to SQLite | [README](crates/keeper/README.md) |
| `crates/api` | Read-only axum + SQLite HTTP API for the web app | [README](crates/api/README.md) |
| `crates/house-bot` | Fills the thinner side of each round, capped | [README](crates/house-bot/README.md) |
| `crates/shadow-client` | Rust client (PDAs, instruction builders, decoders) and the `shadow-admin` CLI | [README](crates/shadow-client/README.md) |
| `web` | Next.js app: explore, combo builder, round pages, portfolio | [README](web/README.md) |
| `scripts` | End-to-end devnet checks | [README](scripts/README.md) |
| `simulator` | Payout attack search and its results | [`sim.rs`](simulator/sim.rs) |

## Run locally

Needs Rust, Node with pnpm 11, and for the program Solana CLI 4.4.2 and Anchor CLI 1.2.2.

**Web app against devnet** (no keys needed):

```sh
cargo run -p api -- seed-demo        # demo rows in ./shadow.sqlite
cargo run -p api                     # http://127.0.0.1:8787

cd web
cp .env.example .env.local           # devnet RPC, program id, house wallet
pnpm install
pnpm dev                             # http://localhost:3000
```

Combo rounds, positions and claims are read from devnet directly. Combo charts and the universe stats come from the API, which only has them when a keeper writes to its DB.

**Full stack on devnet** (operators only: the keeper key must match the program's Config):

```sh
SHADOW_DB=./shadow-devnet.sqlite ROUND_SECS=300 ROUND_EVERY_SECS=300 \
KEEPER_KEYPAIR=~/.config/solana/shadow-devnet-keeper.json cargo run -p keeper -- --submit

HOUSE_KEYPAIR=~/.config/solana/shadow-devnet-house.json cargo run -p house-bot

SHADOW_DB=./shadow-devnet.sqlite cargo run -p api
```

**Program:** `anchor build`, then see [programs/shadow](programs/shadow/README.md#how-to-run) for deploy steps.

## Tests

```sh
anchor build                         # shadow-client tests read target/idl/shadow.json
cargo test --workspace               # unit, property and integration tests, no network
cd web && pnpm test                  # web unit tests, no network
scripts/e2e-combos.sh                # operators: full combo round on devnet with an independent replay
```

Highlights: a property test drives an adversary for 10,000 steps and checks `|r| < 20%` at every step; the program's settle is compared with an independent replay over 400 random paths; conservation is checked over 1,000+ random rounds; 16 of 16 hand-made mutants of the combo rules were caught. Each crate README lists its tests.

## Disclosures

- **Trust point:** the keeper posts trader weights and prices. The program checks them (step timing, price age ≤ 120 s, lag, caps) but cannot verify them against Phoenix or Pyth on-chain yet. The fix is on-chain Phoenix reads and Pyth verification.
- **House bot:** a team wallet takes the thinner side of rounds, capped at 100 test USDC per round and 1,000 open in total. It uses the same instructions as every user and has no special rights. Details in [crates/house-bot](crates/house-bot/README.md).
- **Prices:** CoinGecko by default. Pyth on-chain feeds for BTC and ETH were too stale for the 120 s age rule during the build, and Hermes needs an API key.
- **Test money only:** devnet test USDC minted by the program's faucet.

## Built with

[Anchor](https://www.anchor-lang.com), [Phoenix Rise SDK](https://github.com/Ellipsis-Labs/rise-public) (MIT), [Pyth](https://pyth.network), [CoinGecko API](https://www.coingecko.com/en/api), [Next.js](https://nextjs.org), [Solana wallet adapter](https://github.com/anza-xyz/wallet-adapter), [lightweight-charts](https://github.com/tradingview/lightweight-charts), axum, rusqlite.

## License

MIT
