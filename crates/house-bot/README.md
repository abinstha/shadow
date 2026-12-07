# house-bot

## Disclosure: the house takes the other side

- **What it does:** a bot run by the Shadow team deposits test USDC on the **smaller side** of a round just before the round starts. A lone bet is then matched instead of refunded.
- **Which rounds:** every Open **combo round** on the program, whoever opened it. Index rounds only when `HOUSE_INDEX_ROUNDS=1`.
- **Who it is:** one public wallet, the house wallet (devnet `ETyWzYg23KNmbnadT2aiVckYsxWKhK5VCZPh89jMKMpq`). Its positions are ordinary on-chain positions. Anyone can see them.
- **Capped size:** at most `HOUSE_MAX_PER_ROUND` per round (default 100 test USDC) and `HOUSE_MAX_TOTAL_OPEN` in unclaimed positions in total, over index and combo rounds together (default 1,000).
- **Not a profit strategy:** the house does not predict anything. It only fills the gap between Back and Fade, so it wins or loses exactly what the matched user loses or wins. Its expected result is zero before costs, and it pays transaction fees and position rent.
- **No special rights:** the house uses the same `deposit_combo` / `claim_combo` (and `deposit` / `claim`) instructions as every user. The program gives it no privileges.
- **Test money only:** devnet test USDC from the program faucet. Not real funds.

## How it decides

- **Combo rounds (always on):** every `ComboRound` with status Open, from `getProgramAccounts` (discriminator filter and a status-byte filter at offset 115; each account is decoded and its status checked again).
- **Index rounds (`HOUSE_INDEX_ROUNDS=1` only):** the rounds in index `HOUSE_INDEX_ID`'s slots. Off by default, and then the index is not read at all.
- **Poll:** every `HOUSE_POLL_SECS` (default 15 s, allowed 10-20 s).
- **Timing window:** it deposits only when **10 s <= start_ts - now <= 60 s**. "now" is the chain Clock sysvar, the clock the program uses (`deposit_combo` and `deposit` fail once `now >= start_ts`). The window is 50 s wide, so at least two polls land in it.
- **Side and size:** the smaller of `back_total` and `fade_total`. Amount = min(gap, per-round cap, total cap - open exposure, USDC balance). With no cap hit, the round becomes fully matched (`min(back, fade) == max(back, fade)`).
- **One side, once per round:**
  - The program creates a position with `init` and seeds `[position | combo_position, round, owner, side]`. So there are **no top-ups**.
  - The bot skips any round where the house already holds a position on either side. It never bets both sides.
  - It remembers every deposit it sent in this process, with its side. A send that returned an error may still land, so a retry uses **the same side only**. If the other side has become the smaller one, the bot skips the round (`committed_other_side`).
  - Before each send, it re-reads both house position PDAs of that round.
- **Skips:** balanced round (including 0/0), paused config, total cap reached, zero balance, round not Open, outside the window, too many failed sends.
- **Several rounds in one poll:** index and combo rounds together, earliest start first. Each planned deposit counts against the caps and balance for the next round.
- **Open exposure:** the sum of the amounts of all unclaimed house positions, both kinds, plus every deposit this process sent whose position is not visible on chain yet (RPC lag, or a failed send that may land late).
- **Claims:** each poll, every unclaimed house position (combo and index) whose round is `Settled` is claimed (payout, refund, refund-only or expired). Index positions are claimed even when `HOUSE_INDEX_ROUNDS` is off, because they count against the total cap. Claims run before deposits.
- **Anyone can open combo rounds:** many small lone bets on many rounds cannot pull the house past `HOUSE_MAX_TOTAL_OPEN` (tested with 30 rounds).

## Logs

- One `decision` line per round per poll: round, kind (`combo` or `index`), start_ts, secs_left, back and fade totals, then `skip=<reason>` or `deposit side amount gap bound`.
- `deposited round=... kind=... signature=<sig>` and `claimed round=... kind=... signature=<sig>` after each send.
- A `tick` summary per poll: chain time, paused flag, USDC balance, open exposure, position count, open combo rounds, index rounds.
- At start: house pubkey, RPC URL and its source, index rounds on or off, caps, window, retry bounds, SOL and USDC balances, local clock minus chain clock.
- Secret key bytes are never logged. The key is loaded from a path.

## Failure behaviour

- **Missing or bad config:** exit code 2 with the variable name (for example `HOUSE_KEYPAIR is not set`).
- **Missing key file, or a failed start check:** exit code 1. The error names the path only.
- **RPC reads:** each read is tried 3 times (waits 2 s, then 4 s), with a WARN line per failure.
- **Failed poll:** if a read that every decision needs still fails (clock, Config, house positions, USDC balance, round lists), the poll ends with an ERROR line `poll failed (n/40 in a row)` and **the next poll runs**. Only 40 failed polls in a row (10 min at 15 s) stop the process, with exit code 1.
- **Failed deposit send** (for example a late `DepositClosed`, or an RPC timeout): a WARN line `attempt n/3 ... retrying next poll, same side only`, and the poll goes on with the other rounds. One send per round per poll. After 3 failed sends in a round, an ERROR line `skipping this round`; later polls log `skip=gave_up`.
- **Window closes after a failed send:** an ERROR line, and the round is left (`too_late`).
- **Failed claim:** a WARN line, retried at the next poll. After 3 failures, an ERROR line `skipping this position until restart`. A restart tries it again.

## Configuration (environment)

| Variable | Default | Meaning |
| --- | --- | --- |
| `HOUSE_KEYPAIR` | **required** | Path to the house keypair file (`~/` allowed). |
| `SOLANA_DEVNET_RPC` | `https://api.devnet.solana.com` | RPC URL. The start log says whether the default was used. Set-but-empty is an error. |
| `HOUSE_MAX_PER_ROUND` | `100` | Whole test USDC per round (combo or index), >= 1. |
| `HOUSE_MAX_TOTAL_OPEN` | `1000` | Whole test USDC in unclaimed positions, all rounds, >= 1. |
| `HOUSE_INDEX_ROUNDS` | `0` | `1`: also match index rounds. Any value other than `0` or `1` is an error. |
| `HOUSE_INDEX_ID` | `1` | Index watched when `HOUSE_INDEX_ROUNDS=1`. The index account must then exist at start. |
| `HOUSE_POLL_SECS` | `15` | Poll interval, 10-20 s. |
| `RUST_LOG` | `info` | Log filter. |

## How to run

```sh
HOUSE_KEYPAIR=~/.config/solana/shadow-devnet-house.json \
SOLANA_DEVNET_RPC=https://api.devnet.solana.com \
cargo run -p house-bot
```

- **Needs:** the house test-USDC ATA funded (`shadow-admin faucet --to <house keypair> --amount 1000`). For index rounds add `HOUSE_INDEX_ROUNDS=1`; index `HOUSE_INDEX_ID` must exist.
- **Index-only runs** (for example `scripts/e2e-devnet.sh`) must set `HOUSE_INDEX_ROUNDS=1`. Without it the bot does not match index rounds.
- **Combo matching is not yet run against devnet.** Unit tests only (Dec 6).

## How to test

- `cargo test -p house-bot`: 56 unit tests, no network.
  - **Decision rules:** imbalance on each side, balanced and empty rounds, per-round and total caps (a tie reports the earlier limit), balance limit, timing-window edges (61/60/10/9/0/-5 s), never the other side, no top-up, sent-but-not-visible, paused and not open.
  - **Combos:** same rules for combo rounds, 100 USDC default per-round cap, one total cap shared by index and combo rounds, 30 open combos stay under the total cap.
  - **Bounded retries:** a failed send is retried on the same side only; never the other side when the totals move; skipped after 3 failures; pending sends count against the total cap.
  - **Poll loop (fake chain):** a `DepositClosed` send does not stop the run and other rounds are still matched; one failed poll does not stop the run; a failing round gets 3 sends, one per poll; failed polls are bounded and a good poll resets the count; all Open combos matched, index rounds ignored by default and matched when on; total cap over both kinds; claims of settled combo and index positions only; a failing claim is bounded and does not block deposits.
  - **Config:** required key, defaults, all variables, `HOUSE_INDEX_ROUNDS` 0/1 only, bad numbers, out-of-range values, empty RPC.
  - **Retry:** succeeds after transient errors, gives up after the bound with the last error, backoff 2 s then 4 s.
  - **Layouts:** Clock sysvar id and `unix_timestamp` offset 32 vs the SDK `Clock` type; Position and ComboPosition owner at offset 8; ComboRound status byte at offset 115 (the only byte that differs between Open and Live).

## Costs (devnet)

- **Position rent:** a Position and a ComboPosition are 91 bytes each. `solana rent 91 --url devnet` reported 0.000563925 SOL on Dec 5. The program never closes positions, so this SOL is not returned.
- **Fees:** one signature fee per deposit and per claim.

## Open issues

- **getProgramAccounts:** the bot lists house positions (both kinds) and Open combo rounds with `getProgramAccounts`. Some RPC providers disable it. The public devnet RPC allowed it on Dec 5 (`shadow-admin show` uses the same call). The combo calls are not yet run against devnet.
- **Slow confirmation:** `send_and_confirm_transaction` can block until the blockhash expires. Other rounds in the same poll wait meanwhile. A deposit that lands after `start_ts` is rejected by the program (`DepositClosed`); the bot logs it and goes on.
- **Pending exposure is conservative:** a failed send counts against the total cap until its round leaves Open, even when it never landed.
- **One process only:** two bots on the same wallet could both pass the "sent" guard. The program still prevents a second deposit on the same side. Two bots could bet both sides only if they saw different smaller sides at the same moment. Run one instance.
