-- Shadow read-API schema (SQLite).
--
-- Writer: the keeper (crates/keeper). Reader: the API (crates/api).
-- The API runs this file on startup; every statement is idempotent.
--
-- Units (match PLAN.md):
--   *_ts            unix seconds (UTC)
--   index values    u64 at 1e9 (INDEX_ONE = 1_000_000_000)
--   returns         i64 at 1e9 (RET_ONE; 50_000_000 = 5%)
--   weights         i32 basis points (10_000 = 1x), assets ordered [SOL, BTC, ETH]
--   USDC amounts    u64 base units (1e6)
--   equity/notional USD at 1e6 (USDC base units), signed
--   base_size       signed asset size at 1e8 (same scale as prices)
-- SQLite INTEGER is i64. Every u64 column has a CHECK (>= 0). The API rejects
-- a negative value in a u64 column as a data error; it never clamps.
--
-- source: who wrote the row. 'keeper' for live data, 'demo' for seed-demo rows.
-- Remove demo data with: DELETE FROM <table> WHERE source = 'demo';

PRAGMA foreign_keys = ON;

-- One row per index market (e.g. "Top 10 by open size").
CREATE TABLE IF NOT EXISTS indexes (
    id           TEXT PRIMARY KEY,                 -- stable slug, e.g. 'top10-size'
    name         TEXT NOT NULL,                    -- display name
    value        INTEGER NOT NULL CHECK (value >= 0),  -- latest index value, 1e9
    last_step_ts INTEGER NOT NULL,                 -- ts of the step that produced value
    source       TEXT NOT NULL
);

-- Current members of an index (trader pubkeys, base58). Members freeze at
-- round start; this table holds the set for the current/next round.
CREATE TABLE IF NOT EXISTS index_members (
    index_id TEXT NOT NULL REFERENCES indexes(id) ON DELETE CASCADE,
    slot     INTEGER NOT NULL CHECK (slot >= 0 AND slot < 10),  -- display order
    trader   TEXT NOT NULL,                        -- trader pubkey (base58)
    source   TEXT NOT NULL,
    PRIMARY KEY (index_id, slot),
    UNIQUE (index_id, trader)
);

-- Index value after each step (STEP_SECS = 60).
CREATE TABLE IF NOT EXISTS index_history (
    index_id TEXT NOT NULL REFERENCES indexes(id) ON DELETE CASCADE,
    ts       INTEGER NOT NULL,
    value    INTEGER NOT NULL CHECK (value >= 0),  -- 1e9
    source   TEXT NOT NULL,
    PRIMARY KEY (index_id, ts)
);

-- Latest snapshot of a Phoenix trader.
CREATE TABLE IF NOT EXISTS traders (
    pubkey     TEXT PRIMARY KEY,                   -- base58
    equity     INTEGER NOT NULL,                   -- USD at 1e6, signed
    w_sol_bps  INTEGER NOT NULL,                   -- weight per asset, bps
    w_btc_bps  INTEGER NOT NULL,
    w_eth_bps  INTEGER NOT NULL,
    updated_ts INTEGER NOT NULL,
    source     TEXT NOT NULL
);

-- Open perp positions of a trader at its latest snapshot.
CREATE TABLE IF NOT EXISTS trader_positions (
    trader    TEXT NOT NULL REFERENCES traders(pubkey) ON DELETE CASCADE,
    asset     TEXT NOT NULL CHECK (asset IN ('SOL', 'BTC', 'ETH')),
    base_size INTEGER NOT NULL,                    -- signed, 1e8; < 0 is short
    notional  INTEGER NOT NULL,                    -- signed USD at 1e6
    source    TEXT NOT NULL,
    PRIMARY KEY (trader, asset)
);

-- Trader snapshots over time.
CREATE TABLE IF NOT EXISTS trader_history (
    trader    TEXT NOT NULL REFERENCES traders(pubkey) ON DELETE CASCADE,
    ts        INTEGER NOT NULL,
    equity    INTEGER NOT NULL,                    -- USD at 1e6, signed
    w_sol_bps INTEGER NOT NULL,
    w_btc_bps INTEGER NOT NULL,
    w_eth_bps INTEGER NOT NULL,
    source    TEXT NOT NULL,
    PRIMARY KEY (trader, ts)
);

-- Rounds (mirror of the on-chain Round account). 24 h long, one opens per hour.
CREATE TABLE IF NOT EXISTS rounds (
    index_id      TEXT NOT NULL REFERENCES indexes(id) ON DELETE CASCADE,
    round_id      INTEGER NOT NULL CHECK (round_id >= 0),
    start_ts      INTEGER NOT NULL,
    end_ts        INTEGER NOT NULL CHECK (end_ts > start_ts),
    status        TEXT NOT NULL CHECK (status IN ('open', 'live', 'settled')),
    back_total    INTEGER NOT NULL CHECK (back_total >= 0),     -- USDC 1e6
    fade_total    INTEGER NOT NULL CHECK (fade_total >= 0),     -- USDC 1e6
    matched_total INTEGER NOT NULL CHECK (matched_total >= 0),  -- USDC 1e6
    start_value   INTEGER CHECK (start_value >= 0),  -- 1e9; NULL while 'open'
    final_return  INTEGER,                           -- 1e9; NULL until 'settled'
    source        TEXT NOT NULL,
    PRIMARY KEY (index_id, round_id)
);

-- User deposits (mirror of the on-chain Position account).
CREATE TABLE IF NOT EXISTS positions (
    address  TEXT PRIMARY KEY,                     -- Position account pubkey
    owner    TEXT NOT NULL,                        -- wallet pubkey
    index_id TEXT NOT NULL,
    round_id INTEGER NOT NULL,
    side     TEXT NOT NULL CHECK (side IN ('back', 'fade')),
    amount   INTEGER NOT NULL CHECK (amount >= 0), -- USDC 1e6
    offset_amount INTEGER NOT NULL CHECK (offset_amount >= 0), -- side total before this deposit
    matched  INTEGER CHECK (matched >= 0),         -- NULL until the round starts
    claimed  INTEGER NOT NULL CHECK (claimed IN (0, 1)),
    payout   INTEGER CHECK (payout >= 0),          -- matched payout + unmatched refund; NULL until settled
    source   TEXT NOT NULL,
    FOREIGN KEY (index_id, round_id) REFERENCES rounds(index_id, round_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS positions_owner ON positions(owner);

-- Stats input: wallets seen by the program (faucet or deposit).
CREATE TABLE IF NOT EXISTS wallets (
    pubkey        TEXT PRIMARY KEY,
    first_seen_ts INTEGER NOT NULL,
    source        TEXT NOT NULL
);

-- ---------------------------------------------------------------- Round 3: open combos
-- Mirror of the on-chain Feed universe, ComboRound and ComboPosition accounts.
-- Writer: keeper --submit. Round and position keys are account pubkeys (base58).

-- Universe traders users may pick (Feed.universe), with the weights the keeper
-- posted in its last post_feed. Replaced as a whole every step.
CREATE TABLE IF NOT EXISTS universe (
    slot             INTEGER PRIMARY KEY CHECK (slot >= 0 AND slot < 20),
    pubkey           TEXT NOT NULL UNIQUE,         -- Phoenix trader account
    authority        TEXT NOT NULL,                -- owner wallet (mainnet trader account header)
    equity           INTEGER,                      -- USD at 1e6, signed; NULL when the trader
                                                   -- is not in the active set (weights are 0)
    w_sol_bps        INTEGER NOT NULL,
    w_btc_bps        INTEGER NOT NULL,
    w_eth_bps        INTEGER NOT NULL,
    net_exposure_bps INTEGER NOT NULL CHECK (net_exposure_bps >= 0),  -- sum of |w|
    epoch            INTEGER NOT NULL CHECK (epoch >= 0),              -- Feed.universe_epoch
    updated_ts       INTEGER NOT NULL,             -- step_ts of the weights
    source           TEXT NOT NULL
);

-- Combo rounds (every ComboRound account, preset or user-made).
CREATE TABLE IF NOT EXISTS combo_rounds (
    address        TEXT PRIMARY KEY,               -- ComboRound account
    members        TEXT NOT NULL,                  -- universe slots, comma-separated, ascending
    universe_epoch INTEGER NOT NULL CHECK (universe_epoch >= 0),
    opener         TEXT NOT NULL,                  -- wallet that paid the rent
    start_ts       INTEGER NOT NULL,
    end_ts         INTEGER NOT NULL CHECK (end_ts > start_ts),
    status         TEXT NOT NULL CHECK (status IN ('open', 'live', 'settled')),
    back_total     INTEGER NOT NULL CHECK (back_total >= 0),     -- USDC 1e6
    fade_total     INTEGER NOT NULL CHECK (fade_total >= 0),     -- USDC 1e6
    matched_total  INTEGER NOT NULL CHECK (matched_total >= 0),  -- USDC 1e6
    refund_only    INTEGER NOT NULL CHECK (refund_only IN (0, 1)),
    end_value      INTEGER CHECK (end_value >= 0),  -- 1e9; NULL until settled by replay
    final_return   INTEGER,                         -- 1e9; NULL until settled (0 if refund-only)
    live_ts        INTEGER,                         -- last step of the off-chain replay
    live_return    INTEGER,                         -- 1e9 return at live_ts; NULL before the first step
    source         TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS combo_rounds_status ON combo_rounds(status, start_ts);

-- Preset names of rounds the keeper opened (or found already open with the
-- same members). User-made rounds have no row.
CREATE TABLE IF NOT EXISTS combo_presets (
    round    TEXT PRIMARY KEY,                     -- ComboRound account
    name     TEXT NOT NULL,                        -- e.g. 'Top 10'
    start_ts INTEGER NOT NULL,
    source   TEXT NOT NULL,
    UNIQUE (name, start_ts)
);

-- Off-chain replay of a combo round for charts (the keeper runs the program's
-- own shadow::combo::replay). The on-chain settle is the source of truth.
CREATE TABLE IF NOT EXISTS combo_history (
    round  TEXT NOT NULL REFERENCES combo_rounds(address) ON DELETE CASCADE,
    ts     INTEGER NOT NULL,
    value  INTEGER NOT NULL CHECK (value >= 0),    -- 1e9, the round starts at 1_000_000_000
    source TEXT NOT NULL,
    PRIMARY KEY (round, ts)
);

-- Combo deposits (every ComboPosition account).
CREATE TABLE IF NOT EXISTS combo_positions (
    address       TEXT PRIMARY KEY,                -- ComboPosition account
    owner         TEXT NOT NULL,
    round         TEXT NOT NULL REFERENCES combo_rounds(address) ON DELETE CASCADE,
    side          TEXT NOT NULL CHECK (side IN ('back', 'fade')),
    amount        INTEGER NOT NULL CHECK (amount >= 0),          -- USDC 1e6
    offset_amount INTEGER NOT NULL CHECK (offset_amount >= 0),
    matched       INTEGER CHECK (matched >= 0),    -- NULL until the round starts
    claimed       INTEGER NOT NULL CHECK (claimed IN (0, 1)),
    payout        INTEGER CHECK (payout >= 0),     -- NULL until settled
    source        TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS combo_positions_owner ON combo_positions(owner);
