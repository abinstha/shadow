#!/usr/bin/env bash
# End-to-end devnet run: keeper --submit + house-bot, one user Fade deposit,
# house match on Back, start, steps, settle, claims, money and API checks.
#
#   scripts/e2e-devnet.sh            # leaves keeper and house-bot running if healthy
#   STOP_AT_END=1 scripts/e2e-devnet.sh
#
# Keypairs are passed by path only. Secret bytes are never printed.
# Exits non-zero on the first failed check, with the reason on stderr.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"

URL="${SOLANA_DEVNET_RPC:-https://api.devnet.solana.com}"
DB="${SHADOW_DB:-$ROOT/shadow-devnet.sqlite}"
ROUND_SECS="${ROUND_SECS:-300}"
ROUND_EVERY_SECS="${ROUND_EVERY_SECS:-300}"
STAKE="${STAKE:-50}"          # whole test USDC, user deposit on Fade
API_PORT="${API_PORT:-8788}"
STOP_AT_END="${STOP_AT_END:-0}"
KEYS="$HOME/.config/solana"
USER_KP="$KEYS/shadow-devnet-user.json"
HOUSE_KP="$KEYS/shadow-devnet-house.json"
KEEPER_KP="$KEYS/shadow-devnet-keeper.json"
ADMIN_KP="$KEYS/shadow-devnet-deployer.json"
MINT=12z29etHUW2K4evw8GtGB3Br352qQRF48SR33xzKLs7Q
VAULT=8QfJEVypiLjqfiv4wfvnCZC5cmtoweoKCybxH3NnKQ51
OUT="$ROOT/target/e2e/$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -p "$OUT"

log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "$OUT/e2e.log" >&2; }
die() { log "FAIL: $*"; exit 1; }
pubkey() { solana-keygen pubkey "$1"; }
usdc_base() { # owner pubkey -> balance in base units (1e6)
  spl-token balance "$MINT" --owner "$1" --url "$URL" | python3 -I -c 'import sys,decimal;print(int(decimal.Decimal(sys.stdin.read().strip())*1000000))'
}
vault_base() {
  spl-token balance --address "$VAULT" --url "$URL" | python3 -I -c 'import sys,decimal;print(int(decimal.Decimal(sys.stdin.read().strip())*1000000))'
}
# round line for a start_ts from `shadow-admin show`; fields by keyword
round_field() { # start_ts key
  ./target/debug/shadow-admin --url "$URL" show 2>/dev/null \
    | awk -v s="$1" -v k="$2" '$1=="round" && $6==s { for (i=1;i<=NF;i++) if ($i==k) print $(i+1); st=$11; if (k=="status") print st }' \
    | head -1
}
alive() { kill -0 "$1" 2>/dev/null; }

USER_PK="$(pubkey "$USER_KP")"
HOUSE_PK="$(pubkey "$HOUSE_KP")"
log "out=$OUT db=$DB round=${ROUND_SECS}s every=${ROUND_EVERY_SECS}s stake=$STAKE user=$USER_PK house=$HOUSE_PK"

cargo build -q -p keeper -p house-bot -p shadow-client -p api --bins --examples

# ---- before ----
VAULT0="$(vault_base)"; USER0="$(usdc_base "$USER_PK")"; HOUSE0="$(usdc_base "$HOUSE_PK")"
log "before: vault=$VAULT0 user=$USER0 house=$HOUSE0 (USDC base units)"

# ---- 1. keeper + house-bot ----
SHADOW_DB="$DB" ROUND_SECS="$ROUND_SECS" ROUND_EVERY_SECS="$ROUND_EVERY_SECS" \
  SOLANA_DEVNET_RPC="$URL" KEEPER_KEYPAIR="$KEEPER_KP" KEEPER_ADMIN_KEYPAIR="$ADMIN_KP" \
  nohup ./target/debug/keeper --submit >"$OUT/keeper.log" 2>&1 &
KEEPER_PID=$!
HOUSE_KEYPAIR="$HOUSE_KP" SOLANA_DEVNET_RPC="$URL" \
  nohup ./target/debug/house-bot >"$OUT/house-bot.log" 2>&1 &
HOUSE_PID=$!
echo "$KEEPER_PID" >"$OUT/keeper.pid"; echo "$HOUSE_PID" >"$OUT/house-bot.pid"
log "keeper pid=$KEEPER_PID house-bot pid=$HOUSE_PID"
sleep 20
alive "$KEEPER_PID" || die "keeper exited: $(tail -5 "$OUT/keeper.log")"
alive "$HOUSE_PID" || die "house-bot exited: $(tail -5 "$OUT/house-bot.log")"

# ---- 2. pick the next open round that starts >= 90 s from now ----
TARGET=""
for _ in $(seq 1 40); do
  now=$(date -u +%s)
  TARGET="$(./target/debug/shadow-admin --url "$URL" show 2>/dev/null \
    | awk -v now="$now" '$1=="round" && $11=="Open" && $6-now>=90 {print $6}' | sort -n | head -1)"
  [ -n "$TARGET" ] && break
  sleep 15
done
[ -n "$TARGET" ] || die "no open round starting >= 90 s ahead after 10 min"
log "target round start_ts=$TARGET ($(( TARGET - $(date -u +%s) )) s ahead)"

if [ "$USER0" -lt $(( STAKE * 1000000 )) ]; then
  ./target/debug/shadow-admin --url "$URL" faucet --to "$USER_KP" --amount 1000 2>&1 | tee -a "$OUT/e2e.log"
  USER0="$(usdc_base "$USER_PK")"
fi
SHADOW_RPC_URL="$URL" ./target/debug/examples/bet deposit --owner "$USER_KP" --start "$TARGET" --side fade --amount "$STAKE" \
  | tee -a "$OUT/e2e.log" || die "user deposit failed"
USER1="$(usdc_base "$USER_PK")"
[ $(( USER0 - USER1 )) -eq $(( STAKE * 1000000 )) ] || die "user balance moved by $(( USER0 - USER1 )), expected $(( STAKE * 1000000 ))"

# ---- 3. house match, start, settle ----
wait_status() { # want, timeout secs
  local t=0 st
  while [ "$t" -lt "$2" ]; do
    st="$(round_field "$TARGET" status)"
    [ "$st" = "$1" ] && return 0
    alive "$KEEPER_PID" || die "keeper exited: $(tail -5 "$OUT/keeper.log")"
    alive "$HOUSE_PID" || die "house-bot exited: $(tail -5 "$OUT/house-bot.log")"
    sleep 15; t=$(( t + 15 ))
  done
  die "round $TARGET not $1 after $2 s (last status: $st)"
}
wait_status Live $(( TARGET - $(date -u +%s) + 180 ))
BACK="$(round_field "$TARGET" back)"; FADE="$(round_field "$TARGET" fade)"; MATCHED="$(round_field "$TARGET" matched)"
log "live: back=$BACK fade=$FADE matched=$MATCHED"
grep "deposited round=" "$OUT/house-bot.log" | tee -a "$OUT/e2e.log" || die "no house deposit in log"
[ "$MATCHED" = "$(( STAKE * 1000000 ))" ] || die "matched=$MATCHED, expected $(( STAKE * 1000000 ))"

wait_status Settled $(( ROUND_SECS + 240 ))
R="$(round_field "$TARGET" return)"
log "settled: final_return_1e9=$R"

# ---- user claim, then wait for the house claim ----
SHADOW_RPC_URL="$URL" ./target/debug/examples/bet claim --owner "$USER_KP" --start "$TARGET" --side fade \
  | tee -a "$OUT/e2e.log" || die "user claim failed"
ROUND_PDA="$(./target/debug/shadow-admin --url "$URL" show | awk -v s="$TARGET" '$1=="round" && $6==s {print $2}')"
for _ in $(seq 1 12); do
  grep -q "claimed round=$ROUND_PDA" "$OUT/house-bot.log" && break
  sleep 10
done
grep "claimed round=$ROUND_PDA" "$OUT/house-bot.log" | tee -a "$OUT/e2e.log" || die "house did not claim round $ROUND_PDA"

# ---- 4. money ----
VAULT2="$(vault_base)"; USER2="$(usdc_base "$USER_PK")"; HOUSE2="$(usdc_base "$HOUSE_PK")"
log "after: vault=$VAULT2 user=$USER2 house=$HOUSE2"
python3 -I - "$STAKE" "$R" "$BACK" "$FADE" "$MATCHED" "$USER1" "$USER2" "$HOUSE0" "$HOUSE2" "$VAULT0" "$VAULT2" <<'PY' | tee -a "$OUT/e2e.log"
import sys
stake, r, back, fade, matched, u1, u2, h0, h2, v0, v2 = map(int, sys.argv[1:])
stake *= 1_000_000
RET_ONE, CAP, K = 1_000_000_000, 200_000_000, 5
def payout(a, sign, r):  # independent copy of index_math::payout
    rc = max(-CAP, min(CAP, r))
    return a * (RET_ONE + K * sign * rc) // RET_ONE
user_exp = payout(matched, -1, r) + (stake - matched)          # user is Fade, offset 0
house_dep = back                                               # house is the only Back
house_exp = payout(matched, +1, r) + (house_dep - matched)
user_got, house_got = u2 - u1, h2 - h0 + house_dep
print(f"user payout: got {user_got} expected {user_exp}")
print(f"house payout: got {house_got} expected {house_exp} (house net {h2 - h0:+d})")
print(f"claims {user_got + house_got} <= deposits {back + fade}: {user_got + house_got <= back + fade}")
print(f"vault: before {v0} after {v2} (delta {v2 - v0}, dust from this round {back + fade - user_got - house_got})")
ok = user_got == user_exp and house_got == house_exp and user_got + house_got <= back + fade \
     and v2 - v0 == back + fade - user_got - house_got
print("MONEY OK" if ok else "MONEY MISMATCH")
sys.exit(0 if ok else 1)
PY

# ---- 5. API on a second port ----
API_ADDR="127.0.0.1:$API_PORT" SHADOW_DB="$DB" nohup ./target/debug/api >"$OUT/api.log" 2>&1 &
API_PID=$!
sleep 3
curl -fsS "http://127.0.0.1:$API_PORT/indexes" >"$OUT/api-indexes.json"
curl -fsS "http://127.0.0.1:$API_PORT/indexes/top10-phoenix/rounds" >"$OUT/api-rounds.json"
curl -fsS "http://127.0.0.1:$API_PORT/positions/$USER_PK" >"$OUT/api-positions.json"
kill "$API_PID"
jq -c ".[] | select(.round_id == $TARGET)" "$OUT/api-rounds.json" | tee -a "$OUT/e2e.log"
jq -c ".[] | select(.round_id == $TARGET)" "$OUT/api-positions.json" | tee -a "$OUT/e2e.log"
jq -e ".[] | select(.round_id == $TARGET and .status == \"settled\" and .matched_total == \"$MATCHED\" and .final_return == \"$R\")" \
  "$OUT/api-rounds.json" >/dev/null || die "API round row does not match the chain"
jq -e ".[] | select(.round_id == $TARGET and .side == \"fade\" and .payout == \"$(( USER2 - USER1 ))\")" \
  "$OUT/api-positions.json" >/dev/null || die "API position payout does not match the claim"
log "API OK"

grep -E "confirmed: |signature=" "$OUT/keeper.log" "$OUT/house-bot.log" >"$OUT/signatures.txt" || true
if [ "$STOP_AT_END" = 1 ]; then
  kill "$KEEPER_PID" "$HOUSE_PID"; log "stopped keeper and house-bot"
else
  log "left running: keeper pid=$KEEPER_PID log=$OUT/keeper.log; house-bot pid=$HOUSE_PID log=$OUT/house-bot.log"
fi
log "E2E PASS round=$TARGET"
