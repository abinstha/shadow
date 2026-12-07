# web

## Purpose

- **Next.js frontend** for Shadow: **Fade the whales.** Back or fade groups (**combos**) of top Phoenix traders.
- Stack: Next.js 16.4.6 (App Router, TypeScript), pnpm 11, `@solana/wallet-adapter-react` 0.15.40, lightweight-charts 5.3.0, **`@anchor-lang/core` 1.2.2** (npm `version` checked Dec 5: 1.2.2 is the latest 1.x).
- **Reads:** the read API (`crates/api`) for index values, history, rounds, members, the combo universe stats and combo replays. Devnet RPC for the Feed, round accounts, positions and balances.
- **Writes:** the on-chain program on **devnet** (`7FKuKJfqQEKLg4zGBaj2XL4nfA62Y8pMfsTgZJjLHvuq`): `faucet`, `deposit`, `claim`; combos: `open_combo_round` + `deposit_combo` (one transaction), `deposit_combo`, `claim_combo`.

## Pages

- `/`: **Fade the whales.**
  - **Preset combo cards** (Top 10, Top 5, Biggest longs, Biggest shorts) from `GET /combos?status=open|live`: live return and end countdown of the live round, start countdown of the next round, stake, **Back / Fade**, "Max loss = your stake", the book from devnet with **house deposited / matched**. A preset without a round says so.
  - A big **"Build your own combo"** button (`/combo/new`).
  - Below: the classic Index-1 card, shown only when `GET /indexes` has the featured index (otherwise one line says it is missing):
  - live value, 24 h change, live round return, 2 h chart
  - countdowns: next round start and live round end
  - stake input and two big buttons, **Back** and **Fade**; "Max loss = your stake"
  - book from the round account: wallets per side, totals, **house deposit and house matched amount**
- `/index/[id]`: chart, Back/Fade panel, **rounds table** (status, length, totals, return, **your position**, **Claim** when settled), members.
  - The route takes an API id (`top10-phoenix`) or its on-chain id (`1`).
  - Each member row has **"Trade like this on Phoenix"** (see Phoenix links).
- `/combo/new`: **combo builder**.
  - The 20 universe traders: slot order and addresses from the **Feed account on devnet** (source of truth); equity, net exposure and SOL/BTC/ETH direction from `GET /universe`. A slot whose API pubkey differs from the chain shows an error and no stats.
  - Pick **5–10** (checkboxes stop at 10; the button stays off below 5). Text: "at least 5 different owners so no single trader can move it".
  - Length **5 / 10 / 20 min**. Start: the **next 3 steps at or after now + 60 s** (step-aligned).
  - Side and stake, then **one transaction**: `open_combo_round` + `deposit_combo`. If the same members and start already form an open round, it only deposits (`opened: false`).
  - Then it shows the **share link** `/combo/<round>` and the round account.
- `/combo/[round]`: header (name or "Custom combo", status, times, countdown, opener, explorer links), **replay chart** (`GET /combos/{round}/history`), **totals** from the round account, **Back/Fade** while open, **your position** with **Claim** after settle, and the **members** (trader keys only when the round's `universe_epoch` equals the Feed's).
- `/why`: **"Why it can't be gamed"**: rule bullets and one chart (attack edge per design). `/attack-lab` redirects here (307).
- `/portfolio`: the wallet's **combo positions** and index positions read from devnet, with claim amounts and Claim buttons.
- `/trader/[pubkey]`: view-only equity, weights and positions.
- **Header:** "Build a combo" link, devnet badge, faucet button (1,000 test USDC), theme toggle, wallet button (Solflare first, set to devnet).
- **Wallet banner** (on `/`, `/index`, `/portfolio`): wrong network, no devnet SOL for fees, or no test USDC (with the faucet button).

## Program client (`lib/program.ts`)

- **IDL and types are copies** of `target/idl/shadow.json` and `target/types/shadow.ts` in `lib/idl/`. Re-copy them after every `anchor build` that changes the IDL. The sha256 matched at copy time (Dec 5).
- `programId()` requires `NEXT_PUBLIC_PROGRAM_ID` to equal the IDL `address`; otherwise it throws.
- **Writes** return the confirmed signature. The UI shows it with a Solana Explorer link (devnet).
  - `faucet(ctx, amount)`: creates the wallet's test USDC account if missing (ATA `CreateIdempotent`), then mints.
  - `deposit(ctx, {indexId, startTs, side, amount})`: checks first that the round exists and is open, the start is in the future, the wallet has no position on that side, and the balance is enough. Then it sends.
  - `claim(ctx, {round, side})`: checks the round is settled, then sends (with ATA `CreateIdempotent`).
- **Combos** (pure rules in `lib/combo.ts`, constants copied from `programs/shadow/src/constants.rs`):
  - `openOrJoinCombo(ctx, {members, startTs, durationSecs, side, amount})`: checks amount, duration (multiple of 60 in [300, 1200]), start (step-aligned, after now, at most 3,600 s ahead), members (5..=10, distinct, below `universe_len` of the Feed), an existing round (must be open and the same length), the wallet's position on that side, and the balance. Then it sends `open_combo_round` + `deposit_combo` in one transaction, or only `deposit_combo` when the round exists. Returns `{signature, round, opened}`.
  - `depositCombo(ctx, {round, side, amount})`, `claimCombo(ctx, {round, side})` (with ATA `CreateIdempotent`).
  - Every combo write wraps checks and send: errors read `Open combo failed: …`, `Deposit failed: …`, `Claim failed: …`.
  - Reads: `fetchFeed` (hand decoder for the zero-copy Feed header, 9,416 bytes, discriminator from the IDL), `fetchComboRound(s)`, `fetchComboRoundPositions` and `fetchOwnerComboPositions` (memcmp on `round` at 40 / `owner` at 8).
  - PDAs in `lib/solana.ts`: `feedPda`, `comboRoundPda` (members are `members_len` bytes, strictly increasing), `comboPositionPda`.
- **Reads:** `fetchRound(s)`, `fetchRoundPositions` (memcmp on `round`, offset 40), `fetchOwnerPositions` (memcmp on `owner`, offset 8), `usdcBalance`, `summarizeBook`, `positionClaimAmount` (mirror of `rules::claim_amount`).
- **Errors** (`lib/programErrors.ts`): every Shadow error (6000-6038) has readable text plus `[Name code]`. A test fails if the IDL gains an error without text. Anchor constraint errors, "already in use", SPL Token insufficient funds, no SOL, wallet rejection and expired blockhash are mapped too. Unknown errors keep their message.
- **Browser build:** `@anchor-lang/core`'s browser bundle has `require("fs")` in `NodeWallet`. `next.config.ts` aliases `fs` (browser only) to `lib/browser-fs-stub.ts`, which throws if called.

## Phoenix links

- Checked Dec 5 in the www.phoenix.trade JS bundle: the leaderboard opens a trader with **`/portfolio?ghost=<authority>`** (owner wallet). `/trader/<key>` and `/portfolio/<key>` return HTTP 404.
- The API sends trader **account** addresses, not owner wallets. The decoder accepts an optional `authority` field.
  - With `authority`: the row links to `https://www.phoenix.trade/portfolio?ghost=<authority>`.
  - Without it (the API today): the row links to the **Phoenix leaderboard** and says "(leaderboard)".

## Configuration

`.env.local` (no secrets: public addresses only). All values are inlined at **build** time.

| Variable | Default | Use |
| --- | --- | --- |
| `NEXT_PUBLIC_API_URL` | `http://127.0.0.1:8787` | Read API base URL |
| `NEXT_PUBLIC_RPC_URL` | `https://api.devnet.solana.com` | Devnet RPC |
| `NEXT_PUBLIC_PROGRAM_ID` | unset | Program id; must equal the IDL address |
| `NEXT_PUBLIC_FEATURED_INDEX` | `top10-phoenix` | API id of the front-page index |
| `NEXT_PUBLIC_INDEX_CHAIN_IDS` | `top10-phoenix=1` | `apiId=chainId` pairs. A decimal API id maps to itself. Other ids cannot take deposits. |
| `NEXT_PUBLIC_HOUSE_WALLET` | unset | House bot public key, for "house deposited / matched" |

- The `top10-phoenix` = on-chain `1` pair comes from `crates/keeper/README.md` ("Demo index").
- **Wrong network:** the banner checks the RPC genesis hash against devnet, and a Wallet Standard wallet's `chains`. Legacy adapters do not report a network; transactions always go through the devnet RPC.

## Run

```sh
pnpm install
pnpm dev                # http://localhost:3000
# devnet data: run crates/api on the devnet keeper DB
SHADOW_DB=../shadow-devnet.sqlite cargo run -p api
```

## Test

```sh
pnpm lint
pnpm build
pnpm test               # unit tests (no network)
SHADOW_LIVE_API=1 pnpm test                                   # contract test against a running crates/api (also the combo endpoints)
SHADOW_DEVNET_KEYPAIR=<path> pnpm vitest run tests/devnet.program.test.ts   # real devnet signatures
# combo client path on devnet: opens a 5-member round and deposits Fade 20 test USDC
SHADOW_DEVNET_KEYPAIR=<path> SHADOW_DEVNET_OPEN_COMBO=1 pnpm vitest run tests/devnet.combo.test.ts --silent=false
```

- **Combo unit tests** (`tests/combo.test.ts`, `tests/api.combo.test.ts`): member, start and duration rules; preset card choice; Feed decoding at the repr(C) offsets; Feed PDA and a combo round and position PDA equal the devnet accounts; `open_combo_round`, `deposit_combo` and `claim_combo` data and account flags equal the IDL; ComboRound/ComboPosition round-trip; writes fail with readable text before signing; decoders of `/universe`, `/combos`, `/combos/{round}`, `/combos/{round}/history` and `/positions` with `kind`.
- **Devnet combo test** (skipped without `SHADOW_DEVNET_KEYPAIR` and `SHADOW_DEVNET_OPEN_COMBO=1`): reads the Feed, refuses 4 members before signing, opens + deposits in one transaction, then checks the round, the position, the −20 USDC balance change, `active_rounds` + 1, and that a second Fade deposit is refused before signing. Options: `SHADOW_DEVNET_COMBO_MEMBERS` (default `2,5,8,11,14`), `SHADOW_DEVNET_COMBO_LEAD_SECS` (default 1800), `SHADOW_DEVNET_COMBO_DURATION` (default 300).

### Devnet evidence (Dec 6)

- **Open + deposit, one transaction:** signature `4A6cHkgqBRNP1x5RRmbap4fQFMaSLjTuLRXYPQRZhtuCrxMrGHLT2waY5UCZk8qXqjZj9iPBFQQPvMB9Bg42Kf1t`, status Ok. Logs: `OpenComboRound` (17,031 CU), then `DepositCombo` (16,382 CU).
- **Round** `2h8g8bHURnuExrAaCXNL3R6DatcLDFTLtkpCghatwDox`: members [2, 5, 8, 11, 14], epoch 1, start 1796555340, end 1796555640 (300 s), Open, fade 20,000,000, back 0 (`shadow-admin show-combos`). Fade position `Cvpii5nfwokoWb89D49jT1eMAwdNAaNagD2mc6NpoK1t`.
- **User wallet** `7UiB…tbKt`: test USDC 1,002.851847 → 982.851847.
- **Browser check:** headless Chromium on `next start` rendered `/combo/<round>` from devnet (Custom combo, open, Fade 20.00 USDC, Back 0.00 USDC, 1 position) and `/combo/new` with the 20 on-chain traders. API errors were shown because `crates/api` was not running.

- **Unit tests** (`tests/program.test.ts`): PDAs equal the devnet accounts (config, mint, vault, two ATAs, index 1, a round and a position created on devnet). Instruction data and account flags equal the IDL. Account coding round-trips. Book, claim amount and error text.
- **Devnet test** (skipped without `SHADOW_DEVNET_KEYPAIR`): faucet 1 USDC (balance +1,000,000 base units), faucet over the limit (readable `[FaucetAmount 6003]`, no fee), deposit into a missing round (fails before signing). Optional deposit and claim via env (see the file header). The keypair is read by path and never printed.

## Design notes

- **Money is bigint:** amounts are parsed and formatted without floats. Floats are used only for chart drawing.
- **Strict decoding:** every API response is validated (`lib/api.ts`).
- **No silent fallback:** a failed poll keeps the last good data and shows the error. A round in the API but not on chain shows an error and disables the buttons.
- **Refresh:** API polls every 60 s, chain reads every 15 s, and chain reads reload at once after a confirmed transaction.

## Open issues

- **Combo API has no data yet:** `crates/api` serves `/universe` and `/combos` (checked Dec 6 on a copy of the devnet DB: both `[]`, `/combos/<round>` HTTP 404) until the keeper writes combo rows. The pages show the API error next to the data that needs it. Chain data (Feed, rounds, positions, Back/Fade, Claim) works without the API.
- **API shapes followed** (`crates/api/src/routes.rs`): `/universe` `equity` may be `null` (trader not active; shown "not active"); `net_exposure_bps` is the sum of |weights| (column "Exposure"). `/combos` adds `refund_only` and `live_ts`. `/positions` combo rows carry `round` (address) and `round_id` = start_ts.
- **Combo round start and settle** are the keeper's job. The pages show "waiting for the keeper" and do not offer permissionless Start/Settle buttons.
- **House on combos:** the book shows the house wallet's deposits and matched stake. Whether the house bot joins combo rounds is up to `crates/house-bot`.
- **Wallet extension and API-backed combo pages** are not tested in a browser with live API data.

- **Owner wallet in the API:** per-trader Phoenix links need `authority` on `GET /traders/{pubkey}` (crates/api). Until then rows link the leaderboard.
- **House wallet:** the UI shows what the house wallet deposited and what is matched. It does not control the house bot.
- **Wrong-network check** is partial: legacy wallet adapters (Solflare's own adapter) do not report their network.
- **Chart times** come from lightweight-charts in UTC; countdowns and tables use local time.
- **Featured card text** says "ranked by net directional exposure, one account per owner". That is the keeper's ranking for `top10-phoenix`; the web app does not check it.
- **Preview math:** `lib/shadowMath.ts` copies the matching, payout and claim rules for display. `index-math` and the program are the source of truth.
- **Wallet extension:** not tested with a real browser extension. The same client code signed real devnet transactions with a Keypair signer (see the devnet test).
- **Next.js type-check cache:** after a `tsconfig.json` change, delete `.next/cache/.tsbuildinfo`.
