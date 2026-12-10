# Shadow

**Bet on traders, not tokens.**

Every position on Phoenix perps is public on chain. Shadow turns the best traders' live books into a prediction market. Pick a group of top traders, **Back** them if you think they're right, **Fade** them if you think they're about to get wrecked, and get paid five minutes later.

**[Launch the app →](https://shadow-delta-fawn.vercel.app)** · Solana devnet · free test USDC in one click

![Shadow landing page](docs/screenshots/home.png)

## The idea

Copy trading only lets you follow a whale. Shadow lets you take a view on them either way.

The underlying is not a price or a token. It is what real traders are holding right now: Shadow reads their positions from Phoenix mainnet every 60 seconds and turns them into an index you can bet on. That makes it perps and prediction markets in one product, which is exactly this track.

## Why it's different

- **Markets on people.** Each market tracks the live SOL, BTC and ETH positions of real Phoenix traders, pulled straight from mainnet accounts.
- **Anyone can create a market.** Pick 5 to 10 of the top 20 traders, choose a start time and a length, and one transaction opens the round and places your bet. Share the link and let your friends take the other side.
- **Settled by the chain itself.** At the end of a round the program replays every minute of it from its own on-chain feed and computes the result. A 20-minute, 10-trader round settles in about 76k compute units.
- **You can't lose more than your stake.** No liquidations, no funding, no margin calls. Payout is 0 to 2× your stake.
- **Built to resist manipulation.** A whale can't pump their own combo: positions count two minutes late, price moves are capped at ±5% a minute, leverage tapers as the round moves, and every combo needs 5 different owners.
- **There's always a counterparty.** House liquidity matches a lone bet just before the round starts, and any stake left unmatched is refunded.
- **Five-minute rounds.** Fast enough to play between trades.

![Combo builder: pick 5 to 10 of the top 20 Phoenix traders](docs/screenshots/build.png)

## How a round works

1. **Pick a combo.** Build your own from the top 20 Phoenix traders, or take a preset: Top 10, Top 5, Biggest longs, Biggest shorts.
2. **Back or Fade** before the round starts.
3. **Watch it move.** Each minute the combo's value follows the equal-weight basket of its traders' positions, priced against live SOL, BTC and ETH.
4. **Settle.** After the round ends, anyone can call `settle_combo_round`. The program replays the round and records the final return `r`.
5. **Claim.** Back gets `stake × (1 + 5r)`, Fade gets `stake × (1 − 5r)`.

Bets are matched in deposit order: `matched = min(back_total, fade_total)`.

![Portfolio: settled bets on devnet, wins and losses, one-click claim](docs/screenshots/portfolio.png)

## Under the hood

Shadow is built so the numbers can be trusted, not just shown.

- **One math crate for everything.** All index and payout math lives in [`index-math`](crates/index-math/README.md): integers only, `no_std`, checked arithmetic. The program, the keeper and the chart replay all call the same functions, so the chart you watch and the on-chain settlement always agree.
- **A proof, not a hope.** `index-math` ships a proof sketch that a round's return can never reach ±20%, and a property test runs an adversary for 10,000 steps per seed trying to break it.
- **Designed by attack search.** [`simulator/sim.rs`](simulator/sim.rs) uses dynamic programming to find the best manipulation strategy against each candidate payout design, then measures it with Monte Carlo and real 1-minute price days. The shipped design drives that edge to about zero.
- **Tested hard.** The on-chain settle is checked against an independent replay over 400 random paths, money conservation over 1,000+ random rounds, and 16 of 16 hand-made mutants of the combo rules were caught.
- **Proven on devnet.** [`scripts/e2e-combos.sh`](scripts/README.md) runs a real round end to end, decodes the on-chain feed in Python with no shared code, replays the round independently, and checks every payout to the base unit.
- **Real Phoenix data.** [`phoenix-reader`](crates/phoenix-reader/README.md) decodes Phoenix's trader index and trader accounts from raw bytes with the Phoenix Rise SDK, and computes each trader's equity and weights.

## Architecture

```
Phoenix mainnet ──► phoenix-reader ──┐
Price feeds ──────► price-feed ──────┤
                                     ▼
                                  keeper ── post_feed, open/start/settle ──► shadow program (devnet)
                                     │                                         ▲        ▲
                                     ▼                              deposit/claim       │
                                    api ──────────────► web (Next.js) ─────────┘        │
                                                                     house liquidity ───┘
```

| Path | What |
| --- | --- |
| [`programs/shadow`](programs/shadow/README.md) | Anchor program: feed, combo rounds, deposits, settle by replay, claims |
| [`crates/index-math`](crates/index-math/README.md) | Fixed-point index and payout math shared by everything |
| [`crates/phoenix-reader`](crates/phoenix-reader/README.md) | Phoenix mainnet trader accounts to weights |
| [`crates/price-feed`](crates/price-feed/README.md) | SOL, BTC and ETH prices: CoinGecko, Pyth on-chain or Pyth Hermes |
| [`crates/keeper`](crates/keeper/README.md) | Posts the feed every minute, opens preset rounds, starts and settles every round |
| [`crates/api`](crates/api/README.md) | Read API for the web app (axum + SQLite) |
| [`crates/house-bot`](crates/house-bot/README.md) | House liquidity for the thinner side |
| [`crates/shadow-client`](crates/shadow-client/README.md) | Rust client and the `shadow-admin` CLI |
| [`web`](web/README.md) | Next.js app: explore, combo builder, rounds, portfolio |

Program on devnet: [`AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS`](https://explorer.solana.com/address/AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS?cluster=devnet)

## Try it

**In the browser:** open the [app](https://shadow-delta-fawn.vercel.app), connect a Solana wallet set to devnet, click **Get test USDC**, and Back or Fade a combo.

**Locally:**

```sh
cargo run -p api -- seed-demo && cargo run -p api     # read API on :8787

cd web
cp .env.example .env.local
pnpm install && pnpm dev                              # http://localhost:3000
```

**Tests:**

```sh
anchor build && cargo test --workspace
cd web && pnpm test
```

## What's next

- **Fully on-chain feed:** read Phoenix trader accounts and verified Pyth prices inside the program.
- **Mainnet** with real USDC.
- **More markets:** Phoenix lists 115 perp markets; Shadow tracks SOL, BTC and ETH today.
- **Open liquidity:** an LP vault that anyone can deposit into to take the other side.
- **Trader profiles and leaderboards:** follow a trader's track record and bet on them directly.
- **More venues:** any on-chain perp exchange can feed the same markets.

## Built with

[Anchor](https://www.anchor-lang.com), [Phoenix Rise SDK](https://github.com/Ellipsis-Labs/rise-public), [Pyth](https://pyth.network), [CoinGecko API](https://www.coingecko.com/en/api), [Next.js](https://nextjs.org), [Solana wallet adapter](https://github.com/anza-xyz/wallet-adapter), [lightweight-charts](https://github.com/tradingview/lightweight-charts), axum, rusqlite.

Built for the Solana "Perps and Prediction Markets" hackathon. MIT licensed.
