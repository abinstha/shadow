# scripts

## e2e-combos.sh

End-to-end devnet check of Round 3 open combos: user combo + preset -> house match -> start -> feed -> settle by replay -> claims.

```sh
scripts/e2e-combos.sh                 # leaves keeper, house-bot and API running if all checks pass
STOP_AT_END=1 scripts/e2e-combos.sh   # stops them at the end
```

What it does:

1. **Preflight:** fails if a keeper, house-bot or api process already runs, or if `API_PORT` is in use. Builds the binaries.
2. **Starts** `keeper --submit`, `house-bot` and `api` (`API_PORT`, default 8787) in the background. Logs and PIDs go to `target/e2e-combos/<UTC time>/`.
3. **Waits** for the first confirmed `post_feed`, then takes the "before" balances (vault, user, house).
4. **User combo:** the user wallet opens a NEW combo of `MEMBERS` (default `1,4,7,10,13`) starting at the first minute >= now + `LEAD_SECS` (default 150), `ROUND_SECS` long, and deposits `USER_BACK` (default 30) on **Back**.
5. **Preset:** the user deposits `PRESET_FADE` (default 20) on **Fade** in the earliest open `PRESET_NAME` (default "Top 10") round from `GET /combos?status=open` that starts >= 75 s ahead.
6. **Waits** for both rounds to go Live with `matched` = the user stake (house matched), then Settled.
7. **Independent replay:** snapshots the Feed account, decodes the raw bytes in Python (no `shadow-client`), replays each round with a Python copy of the `index-math` rules, and compares with the on-chain `end_value` and `final_return`. It also compares the keeper's SQLite replay.
8. **Claims:** user claims both rounds; waits for both house claims.
9. **Money:** per position, the claim amount from the transaction's token balances equals `payout(matched) + unmatched refund`; claims = `paid_out` <= deposits; vault delta = rounding dust of both rounds.
10. **API:** `/universe` equals the Feed universe; `/combos?status=settled` rows equal the chain; `/combos/{round}/history` equals the independent replay step by step; `/positions/{user}` shows both payouts, claimed.

Environment: `SHADOW_DB`, `ROUND_SECS` / `ROUND_EVERY_SECS` (default 300), `SOLANA_DEVNET_RPC`, `API_PORT`, `USER_BACK`, `PRESET_FADE`, `PRESET_NAME`, `MEMBERS`, `LEAD_SECS`, `STOP_AT_END`.

Exit code: 0 only when every check passes. Each failure prints `FAIL: <reason>`, stops the processes it started and exits 1. Every signature is in `signatures.txt` with an explorer link in `e2e.log`.

Limits:

- **Shared vault:** the vault check assumes no other deposit or claim during the run.
- **Ring window:** the Feed snapshot must be taken before the ring passes `start_ts - 2 steps` (about 25 min after a 5-minute round starts). The script takes it right after settle.
- **Time:** one run takes about 15 minutes with 5-minute rounds.

## e2e-devnet.sh

End-to-end devnet check of the demo loop: deposit -> house match -> start -> steps -> settle -> claim.

```sh
scripts/e2e-devnet.sh                 # leaves keeper and house-bot running if all checks pass
STOP_AT_END=1 scripts/e2e-devnet.sh   # stops them at the end
```

What it does:

1. **Builds** `keeper`, `house-bot`, `shadow-admin`, `api` and the keeper `bet` example.
2. **Starts** `keeper --submit` and `house-bot` in the background. Logs and PIDs go to `target/e2e/<UTC time>/`.
3. **Picks** the earliest Open round that starts at least 90 s from now (before the house window of 10-60 s).
4. **Deposits** `STAKE` (default 50) test USDC on **Fade** with the test user wallet. Faucets 1,000 first if the balance is too low.
5. **Waits** for the house Back deposit, `start_round` (fails unless matched = stake), `settle_round`.
6. **Claims** for the user, then waits for the house-bot claim.
7. **Money check:** user and house payouts equal an independent copy of `index_math::payout`; claims <= deposits; vault delta equals the rounding dust.
8. **API check:** starts a second API on `API_PORT` (default 8788) over the devnet DB, compares the round and the user position with the chain, then stops that API by PID.

Environment: `SHADOW_DB` (default `./shadow-devnet.sqlite`), `ROUND_SECS` / `ROUND_EVERY_SECS` (default 300), `SOLANA_DEVNET_RPC`, `STAKE`, `API_PORT`, `STOP_AT_END`.

Keypairs: read by path from `~/.config/solana/shadow-devnet-{user,house,keeper,deployer}.json`. Secret bytes are never printed.

Exit code: 0 only when every check passes. Each failure prints `FAIL: <reason>` and exits 1. Processes it started stay up after a failure, so you can read their logs (PIDs in `keeper.pid`, `house-bot.pid`).

Limits:

- **Shared wallets:** the money check assumes the house is the only Back depositor in the round and that no other house or vault movement happens during the run. Another wallet in the same round makes it fail loudly.
- **Mirror lag:** the API reads the keeper's SQLite mirror, which updates once per 60 s step. Right after a claim, the API can still show `claimed: false`.
- **Time:** one run takes about 12 minutes with 5-minute rounds.

Last run (Dec 5, 16:24-16:35 UTC): `E2E PASS round=1796488200`, logs in `target/e2e/20261205T162406Z/`.
