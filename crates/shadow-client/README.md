# shadow-client

## Purpose

- **What:** Rust client for the Shadow program (`programs/shadow`). Library plus the `shadow-admin` CLI.
- **Library:** PDA helpers, one instruction builder per program instruction, account decoders (Config, Index, Round, Position, Feed, ComboRound, ComboPosition), RPC helpers, universe ranking.

## Why the program crate, not the IDL

- **Source:** depends on `shadow` with the `no-entrypoint` feature. Builders use the Anchor-generated `shadow::instruction::*` (data) and `shadow::accounts::*` (account metas).
- **Why:** discriminators, argument order and account order come from the same code as the deployed program. They cannot drift.
- **Compiles cleanly:** against `anchor-lang = "=1.2.2"` with `solana-rpc-client` 3.1, `solana-transaction` 3, `solana-keypair` 3. The keeper already uses `shadow` the same way.
- **Check:** `tests/idl.rs` compares every builder with `target/idl/shadow.json` (discriminator, account count, signer and writable flags, fixed addresses). It also fails if the IDL has an instruction with no builder.

## Library API

- **PDAs:** `config_pda`, `mint_pda`, `vault_pda`, `index_pda(id)`, `round_pda(index, start_ts)`, `position_pda(round, owner, side)`, `usdc_ata(owner)`.
- **Instructions:** `init_config`, `faucet`, `create_index`, `open_round(keeper, index, start_ts, duration_secs)`, `deposit`, `start_round`, `post_step`, `settle_round`, `expire_round`, `claim`, `pause`. Plus `create_usdc_ata_idempotent`.
- **Decoders:** `decode_config`, `decode_index` (zero-copy, unaligned-safe copy), `decode_round`, `decode_position`. Each checks the discriminator first.
- **Combo PDAs:** `feed_pda`, `combo_round_pda(members, start_ts)`, `combo_position_pda(round, owner, side)`.
- **Combo instructions:** `init_feed`, `set_universe(admin, traders)`, `post_feed(keeper, step_ts, prices, publish_times, weights)`, `open_combo_round(payer, members, start_ts, duration_secs)`, `deposit_combo`, `start_combo_round(round)`, `settle_combo_round(round)`, `expire_combo_round(round)`, `claim_combo`.
- **Combo decoders:** `decode_feed` (zero-copy, boxed, about 9.4 KB), `decode_combo_round`, `decode_combo_position`. `AccountKind` gained `Feed`, `ComboRound`, `ComboPosition`.
- **Replay off-chain:** `shadow::combo::replay(&feed, members, start_ts, to_ts, on_step)` is the same function settle runs. `on_step(ts, value)` gives the history.
- **Universe (`universe` module):** `live_prices()` (PRICE_SOURCE, default coingecko, no fallback), `fetch_and_rank(phoenix_rpc, prices, n)`, `rank(traders, prices, n)`. Wraps `phoenix_reader::rank_top_by_net_exposure` with `ExposureFilter::DEMO`. Fewer than `n` ranked traders is an error.
- **RPC (`rpc` module):** `client(url)`, `load_keypair(path)`, `send(rpc, ixs, payer, others)`, `account_data`, `program_accounts(kind)`. Commitment `confirmed`.

## shadow-admin CLI

- **RPC:** `--url` or env `SHADOW_RPC_URL`. Default `https://api.devnet.solana.com`.
- **Keypairs:** by path flag only. Secret bytes are never printed. Errors name the path only.

| Command | What it does |
| --- | --- |
| `init-config --admin <path> --keeper <pubkey>` | Creates Config, mint, vault. Admin pays and becomes admin. |
| `create-index --admin <path> --id <u64> --members <pubkey>...` | Admin only. At most 10 members. |
| `faucet --to <keypair path> --amount <whole USDC>` | Creates the wallet's USDC ATA if missing, mints 1..=1000 USDC. The `--to` wallet signs and pays. |
| `open-round --keeper <path> --index <id> --start <unix ts> --duration <secs>` | Keeper only. Duration: multiple of 60 in [300, 86400]. |
| `show` | Prints config, indexes (value, last step, members, used slots) and rounds. |
| `set-universe [--admin <path>] [--traders <pubkey>...] [--top 20] [--phoenix-rpc <url>] [--dry-run]` | Admin only. Without `--traders`: ranks the top `--top` by net exposure at live prices and prints the table. Sends `init_feed` too if the feed is missing. Reads the feed back and checks it. |
| `open-combo [--payer <path>] --members 0,1,2,3,4 --start <unix ts> --duration <secs>` | Anyone. Members must be strictly increasing (refused otherwise, with the sorted form in the error). |
| `show-combos` | Prints the feed (universe, epoch, last_ts, active rounds, ring fill) and every combo round. Live rounds also show the off-chain replay so far. |

- **Defaults:** `--admin` = `~/.config/solana/shadow-devnet-deployer.json`, `--keeper` and `--payer` = `~/.config/solana/shadow-devnet-keeper.json`.
- **set-universe env:** `PRICE_SOURCE` (default `coingecko`), `SOLANA_MAINNET_RPC` (Phoenix reads; default public mainnet RPC).

## How to run

- `cargo build -p shadow-client`
- `./target/debug/shadow-admin show`

## How to test

- `cargo test -p shadow-client`: 9 tests. Builders vs IDL (all 20 instructions), `open_round` and combo arg encoding (`members` as bytes, nested weights array), PDA seeds, decoder round trips and wrong-kind rejection, faucet amount bounds.
- **Needs:** `target/idl/shadow.json` from `anchor build`.
- **LiteSVM test (`tests/litesvm_combo.rs`, ignored by default):** runs the built program in-process. Full 20-step, 10-member combo round: init, universe, faucet, open, deposits, 24 feed posts, start, settle, claims. Checks on-chain settle = host replay, claims conserve deposits, double claim fails, deposit at start fails. Prints CU.
  - **Why ignored:** LiteSVM 0.10 (the newest that resolves with this workspace's Solana 3.x crates and price-feed's `solana-address ^2.9`) fails to load the default SBPF v3 build with `InvalidAccountData`. Build a v1 copy instead:
  - `cd programs/shadow && cargo-build-sbf --arch v1 --sbf-out-dir /tmp/shadow-v1`
  - `SHADOW_SO=/tmp/shadow-v1/shadow.so cargo test -p shadow-client --test litesvm_combo -- --ignored --nocapture`
  - **Dec 6 result:** settle 76,098 CU; post_feed 9,209; open 15,648; deposit 24,018; claim 19,423.

## Devnet runs (Dec 5)

- `init-config`: `47hB79JzuPHR41yk79wKPpbojMrddqM1K8czioNt63KE71HYnbn232U43eDzWRcQRGgoQjKAGv3RM4X4wdNdmLzz`. Config PDA `3AouJXiiYYQCkaAi4qVnBV7oi9HTovyGu67TSzFgrEVi`.
- `faucet` house (`ETyWzYg2...`, 1,000 USDC): `3JfNFkQK4SuT69aHhtGyW9g2JmuQzAWUd8SHFW3SfSnQTVKdSG8ZvMJc8XBLVni3Tg1R8Q9X3kd5x6qNZLYWcrSR`.
- `faucet` user (`7UiB7CGW...`, 1,000 USDC): `2kUWPhVNQxQoK33NnY26PpoLYQWTmc9h1Nvk522auK7Ye4ujqW2QaZQfpCGjdyq1YBdWLVCzoJ6jE4cmjJC9KBrG`.

## Devnet runs (Dec 6, Round 3)

- `set-universe` (top 20 by net exposure, CoinGecko prices aged 9-26 s, `init_feed` in the same transaction): `3HaxmjR8ERJR1VZh9jfbGVr7oDtTLeSWzSH2CTfZZuCwfvwAr31FHGaU4sT6SSZvcs2B96hmz7FqEWseBacqv5Js`. Feed PDA `J2qupHiWHNoBET2WpMSXwSuprgwJ1Sv4JNPU9TB8m5Rt`, universe_len 20, epoch 1, read back and matched.

## Open issues

- **No post-feed or combo deposit/claim commands:** the builders exist; the keeper and web send them.

- **Not covered by the CLI:** deposit, post_step, start/settle/expire, claim, pause. The builders exist; the keeper and house bot send them.
- **No retry:** `send` fails on the first RPC error (e.g. an expired blockhash). The caller decides.
- **`show` uses `getProgramAccounts`:** the public devnet RPC allows it today; some RPCs disable it.
