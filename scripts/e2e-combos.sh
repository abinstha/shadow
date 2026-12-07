#!/usr/bin/env bash
# End-to-end devnet run of Round 3 open combos:
#   keeper --submit + house-bot + API (port 8787),
#   a NEW user combo (5 universe slots, Back) and a Fade in the next "Top 10" preset,
#   house match, start, feed, settle by replay, claims,
#   money check, an independent off-chain replay of the on-chain feed ring, API check.
#
#   scripts/e2e-combos.sh               # leaves keeper, house-bot and API running if healthy
#   STOP_AT_END=1 scripts/e2e-combos.sh
#
# Keypairs are passed by path only. Secret bytes are never printed.
# Exits non-zero on the first failed check (FAIL: <reason>). On a failure it stops
# the processes it started; their logs stay in the output folder.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"

URL="${SOLANA_DEVNET_RPC:-https://api.devnet.solana.com}"
DB="${SHADOW_DB:-$ROOT/shadow-devnet.sqlite}"
ROUND_SECS="${ROUND_SECS:-300}"
ROUND_EVERY_SECS="${ROUND_EVERY_SECS:-300}"
API_PORT="${API_PORT:-8787}"
USER_BACK="${USER_BACK:-30}"          # whole test USDC, user Back in the user combo
PRESET_FADE="${PRESET_FADE:-20}"      # whole test USDC, user Fade in the next preset round
PRESET_NAME="${PRESET_NAME:-Top 10}"
MEMBERS="${MEMBERS:-1,4,7,10,13}"     # universe slots of the user combo, strictly increasing
LEAD_SECS="${LEAD_SECS:-150}"         # user combo starts at the first minute >= now + LEAD_SECS
STOP_AT_END="${STOP_AT_END:-0}"
KEYS="$HOME/.config/solana"
USER_KP="$KEYS/shadow-devnet-user.json"
HOUSE_KP="$KEYS/shadow-devnet-house.json"
KEEPER_KP="$KEYS/shadow-devnet-keeper.json"
MINT=12z29etHUW2K4evw8GtGB3Br352qQRF48SR33xzKLs7Q
VAULT=8QfJEVypiLjqfiv4wfvnCZC5cmtoweoKCybxH3NnKQ51
OUT="$ROOT/target/e2e-combos/$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -p "$OUT"
API="http://127.0.0.1:$API_PORT"
EXPLORER="https://explorer.solana.com/tx"

PIDS=()
log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "$OUT/e2e.log" >&2; }
DIED=""
die() {
  DIED=1
  log "FAIL: $*"
  if [ "${#PIDS[@]}" -gt 0 ]; then   # bash 3.2: "${PIDS[@]}" of an empty array fails under set -u
    for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || true; done
    log "stopped pids ${PIDS[*]}; logs in $OUT"
  fi
  exit 1
}
# Any other non-zero exit (set -e) also stops the processes this run started.
on_exit() {
  local rc=$?
  if [ "$rc" -ne 0 ] && [ -z "$DIED" ]; then
    log "FAIL: unexpected exit code $rc (see output above)"
    if [ "${#PIDS[@]}" -gt 0 ]; then
      for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || true; done
      log "stopped pids ${PIDS[*]}; logs in $OUT"
    fi
  fi
}
trap on_exit EXIT
# Keep the Mac from idle sleep while this script runs. It cannot stop a lid-close
# (clamshell) sleep: on Dec 6 one ended a run (feed stopped, rounds expired).
command -v caffeinate >/dev/null && { caffeinate -i -w $$ & }
sig() { log "signature $1: $2  $EXPLORER/$2?cluster=devnet"; echo "$1 $2" >>"$OUT/signatures.txt"; }
pubkey() { solana-keygen pubkey "$1"; }
to_base() { python3 -I -c 'import sys,decimal;print(int(decimal.Decimal(sys.stdin.read().strip())*1000000))'; }
usdc_base() { spl-token balance "$MINT" --owner "$1" --url "$URL" | to_base; }
vault_base() { spl-token balance --address "$VAULT" --url "$URL" | to_base; }
alive() { kill -0 "$1" 2>/dev/null; }
check_alive() {
  alive "$KEEPER_PID" || die "keeper exited: $(tail -5 "$OUT/keeper.log")"
  alive "$HOUSE_PID" || die "house-bot exited: $(tail -5 "$OUT/house-bot.log")"
  alive "$API_PID" || die "api exited: $(tail -5 "$OUT/api.log")"
}

# ---------------------------------------------------------------- chain reader
# Independent decoder (raw account bytes, no shadow-client), replay and money math.
CHK="$OUT/chk.py"
cat >"$CHK" <<'PY'
import base64, hashlib, json, struct, sys, urllib.request

URL = sys.argv[1]
PROGRAM = "7FKuKJfqQEKLg4zGBaj2XL4nfA62Y8pMfsTgZJjLHvuq"
MINT = "12z29etHUW2K4evw8GtGB3Br352qQRF48SR33xzKLs7Q"
B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
INDEX_ONE = RET_ONE = 1_000_000_000
WEIGHT_ONE, STEP, LAG, CLIP, CAP, K, MAX_LEV = 10_000, 60, 120, 50_000_000, 200_000_000, 5, 20_000
FEED_STEPS, UNIVERSE_MAX = 32, 20
STATUS = {0: "Open", 1: "Live", 2: "Settled"}

def b58(b):
    n = int.from_bytes(b, "big"); s = ""
    while n: n, r = divmod(n, 58); s = B58[r] + s
    return "1" * (len(b) - len(b.lstrip(b"\0"))) + s

def rpc(method, params):
    req = urllib.request.Request(URL, json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(),
                                 {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        out = json.load(r)
    if "error" in out:
        raise SystemExit(f"rpc {method}: {out['error']}")
    return out["result"]

def disc(name): return hashlib.sha256(f"account:{name}".encode()).digest()[:8]

def account(addr):
    v = rpc("getAccountInfo", [addr, {"encoding": "base64", "commitment": "confirmed"}])["value"]
    if v is None: raise SystemExit(f"account {addr} missing")
    if v["owner"] != PROGRAM: raise SystemExit(f"account {addr} owner {v['owner']} is not the program")
    return base64.b64decode(v["data"][0])

def tdiv(a, b):  # Rust integer division (truncates toward zero)
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b >= 0) else -q

def decode_round(b):
    assert b[:8] == disc("ComboRound"), "not a ComboRound"
    o = 8; members = list(b[o:o + 10]); mlen = b[o + 10]; o += 11
    epoch, = struct.unpack_from("<Q", b, o); o += 8
    opener = b58(b[o:o + 32]); o += 32
    start, end, end_value, back, fade, matched, fret = struct.unpack_from("<qqQQQQq", b, o); o += 56
    status, refund = b[o], b[o + 1]; o += 2
    paid, = struct.unpack_from("<Q", b, o); o += 8
    npos, = struct.unpack_from("<I", b, o)
    return dict(members=members[:mlen], epoch=epoch, opener=opener, start=start, end=end, end_value=end_value,
                back=back, fade=fade, matched=matched, final_return=fret, status=STATUS[status],
                refund_only=bool(refund), paid_out=paid, positions=npos)

def decode_position(b):
    assert b[:8] == disc("ComboPosition") and len(b) == 91, "not a ComboPosition"
    amount, offset = struct.unpack_from("<QQ", b, 73)
    return dict(owner=b58(b[8:40]), round=b58(b[40:72]), side="back" if b[72] == 0 else "fade",
                amount=amount, offset=offset, claimed=bool(b[89]))

def decode_feed(b):
    assert b[:8] == disc("Feed") and len(b) == 9416, f"not a Feed ({len(b)} bytes)"
    o = 8; universe = [b58(b[o + 32 * i:o + 32 * i + 32]) for i in range(UNIVERSE_MAX)]; o += 640
    ulen, epoch, last_ts = struct.unpack_from("<QQq", b, o); o += 24 + 24
    active, = struct.unpack_from("<Q", b, o); o += 8
    entries = {}
    for _ in range(FEED_STEPS):
        ts, = struct.unpack_from("<q", b, o)
        prices = list(struct.unpack_from("<3Q", b, o + 8))
        w = struct.unpack_from("<60i", b, o + 32)
        if ts: entries[ts] = (prices, [list(w[3 * i:3 * i + 3]) for i in range(UNIVERSE_MAX)])
        o += 272
    return dict(universe=universe[:ulen], epoch=epoch, last_ts=last_ts, active=active, entries=entries)

# ---- index-math, re-implemented from the PLAN.md spec ----
def step_return(a, b): return max(-CLIP, min(CLIP, tdiv((b - a) * RET_ONE, a)))
def lev_limit(r):
    if abs(r) >= CAP: return 0
    return min(MAX_LEV, (CAP - abs(r) - 1) * WEIGHT_ONE * RET_ONE // (CLIP * (RET_ONE + r)))
def apply_limit(w, r):
    lim, gross = lev_limit(r), sum(abs(x) for x in w)
    return w if gross <= lim else [tdiv(x * lim, gross) for x in w]
def step_index(v, w, rho): return v + tdiv(v * sum(a * b for a, b in zip(w, rho)), WEIGHT_ONE * RET_ONE)
def round_return(s, v):
    mag = abs(v - s) * RET_ONE; q = -(-mag // s)
    return -q if v < s else q
def payout(stake, side, r):
    rc = max(-CAP, min(CAP, r)) * (1 if side == "back" else -1)
    return stake * (RET_ONE + K * rc) // RET_ONE
def matched_amount(offset, amount, total): return max(0, min(amount, total - offset))

def replay(feed, members, start, end):
    v, pts, gaps, now_w = INDEX_ONE, [(start, INDEX_ONE)], 0, 0
    t = start + STEP
    while t <= end:
        e = feed["entries"].get(t - LAG)
        if e: basket = [tdiv(sum(e[1][m][a] for m in members), len(members)) for a in range(3)]
        else: basket, now_w = [0, 0, 0], now_w + 1
        w = apply_limit(basket, round_return(INDEX_ONE, v))
        a, b = feed["entries"].get(t - STEP), feed["entries"].get(t)
        if a and b: rho = [step_return(a[0][i], b[0][i]) for i in range(3)]
        else: rho, gaps = [0, 0, 0], gaps + 1
        v = step_index(v, w, rho); pts.append((t, v)); t += STEP
    return v, round_return(INDEX_ONE, v), pts, gaps, now_w

def positions_of(round_addr):
    res = rpc("getProgramAccounts", [PROGRAM, {"encoding": "base64", "commitment": "confirmed",
              "filters": [{"dataSize": 91}, {"memcmp": {"offset": 40, "bytes": round_addr}}]}])
    out = []
    for a in res:
        b = base64.b64decode(a["account"]["data"][0])
        if b[:8] == disc("ComboPosition"): out.append(dict(decode_position(b), address=a["pubkey"]))
    return out

def claim_delta(signature, owner):
    tx = rpc("getTransaction", [signature, {"encoding": "jsonParsed", "commitment": "confirmed", "maxSupportedTransactionVersion": 0}])
    if tx is None: raise SystemExit(f"tx {signature} not found")
    if tx["meta"]["err"] is not None: raise SystemExit(f"tx {signature} failed: {tx['meta']['err']}")
    def bal(key):
        return sum(int(x["uiTokenAmount"]["amount"]) for x in tx["meta"][key] if x["mint"] == MINT and x.get("owner") == owner)
    return bal("postTokenBalances") - bal("preTokenBalances")

cmd = sys.argv[2]
if cmd == "round":
    r = decode_round(account(sys.argv[3]))
    print(" ".join(f"{k}={','.join(map(str, v)) if isinstance(v, list) else v}" for k, v in r.items()))
elif cmd == "positions":
    for p in positions_of(sys.argv[3]): print(json.dumps(p))
elif cmd == "feed-save":
    v = rpc("getAccountInfo", [sys.argv[3], {"encoding": "base64", "commitment": "confirmed"}])
    json.dump({"slot": v["context"]["slot"], "data": v["value"]["data"][0]}, open(sys.argv[4], "w"))
    f = decode_feed(base64.b64decode(v["value"]["data"][0]))
    print(f"feed snapshot slot {v['context']['slot']}: universe {len(f['universe'])} epoch {f['epoch']} last_ts {f['last_ts']} active {f['active']} entries {len(f['entries'])}")
elif cmd == "universe":
    f = decode_feed(account(sys.argv[3])); print(json.dumps(f["universe"]))
elif cmd == "replay":  # feed snapshot file, round address, output json for history comparison
    feed = decode_feed(base64.b64decode(json.load(open(sys.argv[3]))["data"]))
    r = decode_round(account(sys.argv[4]))
    need = [r["start"] - LAG + STEP * i for i in range((r["end"] - r["start"] + LAG) // STEP + 1)]
    missing = [t for t in need if t not in feed["entries"]]
    value, fret, pts, gaps, now_w = replay(feed, r["members"], r["start"], r["end"])
    json.dump(pts, open(sys.argv[5], "w"))
    print(f"independent replay {sys.argv[4]}: members {r['members']} steps {len(pts) - 1} gaps {gaps} no_weight {now_w} "
          f"missing feed entries {missing}")
    print(f"  off-chain end_value {value} final_return {fret}; on-chain end_value {r['end_value']} final_return {r['final_return']}")
    ok = value == r["end_value"] and fret == r["final_return"] and r["status"] == "Settled"
    print("REPLAY OK" if ok else "REPLAY MISMATCH"); sys.exit(0 if ok else 1)
elif cmd == "money":  # round, then owner:claim_signature pairs
    r = decode_round(account(sys.argv[3]))
    claims = dict(x.split(":") for x in sys.argv[4:])
    pos = positions_of(sys.argv[3]); ok = True; paid = 0
    print(f"round {sys.argv[3]}: back {r['back']} fade {r['fade']} matched {r['matched']} final_return {r['final_return']} "
          f"refund_only {r['refund_only']} paid_out {r['paid_out']} positions {r['positions']}")
    ok &= r["status"] == "Settled" and r["matched"] == min(r["back"], r["fade"]) and len(pos) == r["positions"]
    for p in pos:
        m = 0 if r["refund_only"] else matched_amount(p["offset"], p["amount"], r["matched"])
        exp = p["amount"] if r["refund_only"] else payout(m, p["side"], r["final_return"]) + (p["amount"] - m)
        sigc = claims.get(p["owner"])
        got = claim_delta(sigc, p["owner"]) if sigc else None
        line_ok = got == exp and p["claimed"] and 0 <= got <= 2 * p["amount"]
        ok &= line_ok; paid += got or 0
        print(f"  {p['side']:<4} owner {p['owner']} amount {p['amount']} offset {p['offset']} matched {m} "
              f"expected {exp} claimed_tx {got} claimed {p['claimed']} {'ok' if line_ok else 'MISMATCH'}")
    dust = r["back"] + r["fade"] - paid
    print(f"  claims {paid} <= deposits {r['back'] + r['fade']}; paid_out on chain {r['paid_out']}; dust {dust}")
    ok &= paid == r["paid_out"] and 0 <= dust <= len(pos)
    print(f"DUST {dust}"); print("MONEY OK" if ok else "MONEY MISMATCH"); sys.exit(0 if ok else 1)
else:
    raise SystemExit(f"unknown command {cmd}")
PY
chk() { python3 -I "$CHK" "$URL" "$@"; }
rfield() { chk round "$1" | tr ' ' '\n' | awk -F= -v k="$2" '$1==k {print $2}'; }

# ---------------------------------------------------------------- 0. preflight
USER_PK="$(pubkey "$USER_KP")"; HOUSE_PK="$(pubkey "$HOUSE_KP")"
log "out=$OUT db=$DB round=${ROUND_SECS}s every=${ROUND_EVERY_SECS}s user=$USER_PK house=$HOUSE_PK members=$MEMBERS"
if pgrep -f "target/debug/(keeper|house-bot|api)( |$)" >/dev/null; then
  die "keeper, house-bot or api already running: $(pgrep -fl 'target/debug/(keeper|house-bot|api)( |$)' | tr '\n' ';')"
fi
curl -s -o /dev/null "$API/stats" && die "port $API_PORT is in use"
cargo build -q -p keeper -p house-bot -p shadow-client -p api --bins --examples
FEED="$(./target/debug/shadow-admin --url "$URL" show-combos | awk '$1=="feed" && !f {sub(":","",$2); print $2; f=1}')"   # no early exit: SIGPIPE panics the CLI
[ -n "$FEED" ] || die "no feed in shadow-admin show-combos"
for k in keeper house user; do log "SOL $k: $(solana balance -k "$KEYS/shadow-devnet-$k.json" --url "$URL")"; done

# ---------------------------------------------------------------- 1. start
SHADOW_DB="$DB" ROUND_SECS="$ROUND_SECS" ROUND_EVERY_SECS="$ROUND_EVERY_SECS" \
  SOLANA_DEVNET_RPC="$URL" KEEPER_KEYPAIR="$KEEPER_KP" \
  nohup ./target/debug/keeper --submit >"$OUT/keeper.log" 2>&1 &
KEEPER_PID=$!; PIDS+=("$KEEPER_PID")
HOUSE_KEYPAIR="$HOUSE_KP" SOLANA_DEVNET_RPC="$URL" \
  nohup ./target/debug/house-bot >"$OUT/house-bot.log" 2>&1 &
HOUSE_PID=$!; PIDS+=("$HOUSE_PID")
API_ADDR="127.0.0.1:$API_PORT" SHADOW_DB="$DB" nohup ./target/debug/api >"$OUT/api.log" 2>&1 &
API_PID=$!; PIDS+=("$API_PID")
echo "$KEEPER_PID" >"$OUT/keeper.pid"; echo "$HOUSE_PID" >"$OUT/house-bot.pid"; echo "$API_PID" >"$OUT/api.pid"
log "keeper pid=$KEEPER_PID house-bot pid=$HOUSE_PID api pid=$API_PID"

# first confirmed post_feed (at most 3 steps). The keeper reports it in the step
# summary line: "submit step ts=<ts> ... post_feed=<signature>".
FEED_OK='submit step ts=[0-9]+ .* post_feed=[1-9A-HJ-NP-Za-km-z]{40,}'
for _ in $(seq 1 36); do
  grep -qE "$FEED_OK" "$OUT/keeper.log" && break
  check_alive; sleep 5
done
grep -m1 -oE "step ts=[0-9]+ .* post_feed=[1-9A-HJ-NP-Za-km-z]+" "$OUT/keeper.log" | sed -E 's/ src=.*post_feed=/ post_feed=/' \
  | tee -a "$OUT/e2e.log" >&2 || die "no confirmed post_feed in 3 min"
sleep 20   # one house poll after the keeper step (leftover house claims land before the vault snapshot)
check_alive
VAULT0="$(vault_base)"; USER0="$(usdc_base "$USER_PK")"; HOUSE0="$(usdc_base "$HOUSE_PK")"
log "before: vault=$VAULT0 user=$USER0 house=$HOUSE0 (USDC base units)"
need=$(( (USER_BACK + PRESET_FADE) * 1000000 ))
[ "$USER0" -ge "$need" ] || die "user has $USER0 test USDC base units, needs $need (shadow-admin faucet --to $USER_KP --amount 1000)"

# ---------------------------------------------------------------- 2. user combo + preset Fade
now=$(date -u +%s); USTART=$(( (now + LEAD_SECS + 59) / 60 * 60 ))
OPEN_OUT="$(./target/debug/shadow-admin --url "$URL" open-combo --payer "$USER_KP" --members "$MEMBERS" --start "$USTART" --duration "$ROUND_SECS" 2>&1)" \
  || die "open-combo failed: $OPEN_OUT"
echo "$OPEN_OUT" | tee -a "$OUT/e2e.log" >&2
UROUND="$(echo "$OPEN_OUT" | awk '/combo round PDA:/ {print $4}')"
sig "user open_combo_round $UROUND" "$(echo "$OPEN_OUT" | awk '/open_combo_round signature:/ {print $3}')"
DEP="$(SHADOW_RPC_URL="$URL" ./target/debug/examples/bet deposit-combo --owner "$USER_KP" --round "$UROUND" --side back --amount "$USER_BACK" 2>&1)" \
  || die "user Back deposit failed: $DEP"
sig "user deposit_combo back $USER_BACK $UROUND" "$(echo "$DEP" | sed -n 's/.*signature=//p')"
log "user combo $UROUND start $USTART ($(( USTART - $(date -u +%s) )) s ahead) back $USER_BACK"

PROUND=""; PSTART=""
for _ in $(seq 1 30); do
  now=$(date -u +%s)
  read -r PROUND PSTART < <(curl -fsS "$API/combos?status=open" \
    | jq -r --arg n "$PRESET_NAME" --argjson now "$now" \
      '[.[] | select(.name == $n and .start_ts - $now >= 75)] | sort_by(.start_ts) | .[0] // empty | "\(.round) \(.start_ts)"') || true
  [ -n "$PROUND" ] && break
  check_alive; sleep 15
done
[ -n "$PROUND" ] || die "no open \"$PRESET_NAME\" round starting >= 75 s ahead in /combos after 7 min"
DEP="$(SHADOW_RPC_URL="$URL" ./target/debug/examples/bet deposit-combo --owner "$USER_KP" --round "$PROUND" --side fade --amount "$PRESET_FADE" 2>&1)" \
  || die "user Fade deposit in $PROUND failed: $DEP"
sig "user deposit_combo fade $PRESET_FADE $PROUND" "$(echo "$DEP" | sed -n 's/.*signature=//p')"
log "preset \"$PRESET_NAME\" $PROUND start $PSTART ($(( PSTART - $(date -u +%s) )) s ahead) fade $PRESET_FADE"
USER1="$(usdc_base "$USER_PK")"
[ $(( USER0 - USER1 )) -eq "$need" ] || die "user balance moved by $(( USER0 - USER1 )), expected $need"

# ---------------------------------------------------------------- 3. match, start, settle
wait_status() { # round want timeout
  local t=0 st=""
  while [ "$t" -lt "$3" ]; do
    st="$(rfield "$1" status)" || { log "WARN: read of $1 failed; retrying until the $3 s bound"; st="read-failed"; }
    [ "$st" = "$2" ] && return 0
    check_alive; sleep 15; t=$(( t + 15 ))
  done
  die "round $1 not $2 after $3 s (last status: $st)"
}
LAST_END=$USTART; [ "$PSTART" -gt "$LAST_END" ] && LAST_END=$PSTART
for pair in "$UROUND:$(( USER_BACK * 1000000 ))" "$PROUND:$(( PRESET_FADE * 1000000 ))"; do
  R="${pair%%:*}"; WANT="${pair##*:}"
  start="$(rfield "$R" start)"
  wait_status "$R" Live $(( start - $(date -u +%s) + 240 ))
  log "live $R: $(chk round "$R")"
  grep "deposited round=$R " "$OUT/house-bot.log" | tee -a "$OUT/e2e.log" >&2 || die "no house deposit for $R in log"
  sig "house deposit_combo $R" "$(grep -m1 "deposited round=$R " "$OUT/house-bot.log" | sed -n 's/.*signature=//p')"
  [ "$(rfield "$R" matched)" = "$WANT" ] || die "$R matched=$(rfield "$R" matched), expected $WANT"
  [ "$(rfield "$R" refund_only)" = "False" ] || die "$R is refund-only"
  sig "keeper start_combo_round $R" "$(grep -m1 "start_combo_round($R) confirmed" "$OUT/keeper.log" | sed 's/.*confirmed: //')"
done
for R in "$UROUND" "$PROUND"; do
  end="$(rfield "$R" end)"
  wait_status "$R" Settled $(( end - $(date -u +%s) + 300 ))
  sig "keeper settle_combo_round $R" "$(grep -m1 "settle_combo_round($R) confirmed" "$OUT/keeper.log" | sed 's/.*confirmed: //')"
done
chk feed-save "$FEED" "$OUT/feed-after-settle.json" | tee -a "$OUT/e2e.log" >&2
POPEN="$(grep -m1 "open_combo_round(\[0, 1, 2, 3, 4, 5, 6, 7, 8, 9\], $PSTART, ${ROUND_SECS}s) confirmed" "$OUT/keeper.log" | sed 's/.*confirmed: //' || true)"
[ -n "$POPEN" ] && sig "keeper open_combo_round $PROUND ($PRESET_NAME)" "$POPEN"
grep -E "settle_combo_round\($UROUND\)|settle_combo_round\($PROUND\)" "$OUT/keeper.log" | tee -a "$OUT/e2e.log" >&2 || true

# ---------------------------------------------------------------- 4. independent replay of the on-chain ring
chk replay "$OUT/feed-after-settle.json" "$UROUND" "$OUT/replay-user.json" | tee -a "$OUT/e2e.log" >&2 \
  || die "independent replay differs from the on-chain settle for $UROUND"
chk replay "$OUT/feed-after-settle.json" "$PROUND" "$OUT/replay-preset.json" | tee -a "$OUT/e2e.log" >&2 \
  || die "independent replay differs from the on-chain settle for $PROUND"
KEEPER_LAST="$(sqlite3 "$DB" "SELECT value FROM combo_history WHERE round='$UROUND' ORDER BY ts DESC LIMIT 1")"
[ "$KEEPER_LAST" = "$(rfield "$UROUND" end_value)" ] || die "keeper SQLite replay $KEEPER_LAST != on-chain end_value $(rfield "$UROUND" end_value)"
log "keeper SQLite replay end value $KEEPER_LAST equals the on-chain end_value"

# ---------------------------------------------------------------- 5. claims
UCLAIM="$(SHADOW_RPC_URL="$URL" ./target/debug/examples/bet claim-combo --owner "$USER_KP" --round "$UROUND" --side back 2>&1)" \
  || die "user claim $UROUND failed: $UCLAIM"
UCLAIM_SIG="$(echo "$UCLAIM" | sed -n 's/.*signature=//p')"; sig "user claim_combo $UROUND" "$UCLAIM_SIG"
PCLAIM="$(SHADOW_RPC_URL="$URL" ./target/debug/examples/bet claim-combo --owner "$USER_KP" --round "$PROUND" --side fade 2>&1)" \
  || die "user claim $PROUND failed: $PCLAIM"
PCLAIM_SIG="$(echo "$PCLAIM" | sed -n 's/.*signature=//p')"; sig "user claim_combo $PROUND" "$PCLAIM_SIG"
for R in "$UROUND" "$PROUND"; do
  for _ in $(seq 1 18); do grep -q "claimed round=$R " "$OUT/house-bot.log" && break; check_alive; sleep 10; done
  grep "claimed round=$R " "$OUT/house-bot.log" | tee -a "$OUT/e2e.log" >&2 || die "house did not claim $R in 3 min"
done
HU_SIG="$(grep -m1 "claimed round=$UROUND " "$OUT/house-bot.log" | sed -n 's/.*signature=//p')"; sig "house claim_combo $UROUND" "$HU_SIG"
HP_SIG="$(grep -m1 "claimed round=$PROUND " "$OUT/house-bot.log" | sed -n 's/.*signature=//p')"; sig "house claim_combo $PROUND" "$HP_SIG"

# ---------------------------------------------------------------- 6. money
chk money "$UROUND" "$USER_PK:$UCLAIM_SIG" "$HOUSE_PK:$HU_SIG" | tee "$OUT/money-user.txt" | tee -a "$OUT/e2e.log" >&2 \
  || die "money check failed for $UROUND"
chk money "$PROUND" "$USER_PK:$PCLAIM_SIG" "$HOUSE_PK:$HP_SIG" | tee "$OUT/money-preset.txt" | tee -a "$OUT/e2e.log" >&2 \
  || die "money check failed for $PROUND"
DUST=$(( $(awk '/^DUST/ {print $2}' "$OUT/money-user.txt") + $(awk '/^DUST/ {print $2}' "$OUT/money-preset.txt") ))
VAULT2="$(vault_base)"
log "vault before $VAULT0 after $VAULT2 delta $(( VAULT2 - VAULT0 )) dust of both rounds $DUST"
[ $(( VAULT2 - VAULT0 )) -eq "$DUST" ] || die "vault delta $(( VAULT2 - VAULT0 )) != dust $DUST (other vault movement during the run?)"

# ---------------------------------------------------------------- 7. API (mirror lags up to one step)
for _ in $(seq 1 12); do
  curl -fsS "$API/positions/$USER_PK" >"$OUT/api-positions.json"
  n=$(jq --arg u "$UROUND" --arg p "$PROUND" '[.[] | select(.kind == "combo" and (.round == $u or .round == $p) and .claimed == true)] | length' "$OUT/api-positions.json")
  [ "$n" = 2 ] && break
  check_alive; sleep 15
done
curl -fsS "$API/universe" >"$OUT/api-universe.json"
curl -fsS "$API/combos?status=settled" >"$OUT/api-combos-settled.json"
curl -fsS "$API/combos/$UROUND/history" >"$OUT/api-history-user.json"
curl -fsS "$API/combos/$PROUND/history" >"$OUT/api-history-preset.json"
UNIV="$(chk universe "$FEED")"
jq -e --argjson u "$UNIV" 'length == ($u|length) and ([.[].pubkey] == $u) and ([.[].slot] == [range(0; $u|length)])' \
  "$OUT/api-universe.json" >/dev/null || die "/universe does not match the Feed universe"
log "API /universe: $(jq length "$OUT/api-universe.json") rows, pubkeys equal the on-chain Feed universe in slot order"
for R in "$UROUND" "$PROUND"; do
  row="$(jq -c --arg r "$R" '.[] | select(.round == $r)' "$OUT/api-combos-settled.json")"
  log "API /combos $R: $row"
  [ -n "$row" ] || die "/combos?status=settled has no row for $R"
  echo "$row" | jq -e --arg b "$(rfield "$R" back)" --arg f "$(rfield "$R" fade)" --arg m "$(rfield "$R" matched)" \
    --arg fr "$(rfield "$R" final_return)" --argjson mem "[$(rfield "$R" members)]" \
    '.back_total == $b and .fade_total == $f and .matched_total == $m and .final_return == $fr and .members == $mem and .refund_only == false' \
    >/dev/null || die "/combos row for $R does not match the chain"
done
jq -e --arg r "$PROUND" --arg n "$PRESET_NAME" '.[] | select(.round == $r and .name == $n)' "$OUT/api-combos-settled.json" >/dev/null \
  || die "/combos: $PROUND is not named $PRESET_NAME"
jq -e --arg r "$UROUND" '.[] | select(.round == $r and .name == null)' "$OUT/api-combos-settled.json" >/dev/null \
  || die "/combos: user round $UROUND has a preset name"
for pair in "user:$UROUND" "preset:$PROUND"; do
  k="${pair%%:*}"; R="${pair##*:}"
  jq -e --slurpfile mine "$OUT/replay-$k.json" '[.[] | [.ts, (.value|tonumber)]] == $mine[0]' "$OUT/api-history-$k.json" >/dev/null \
    || die "/combos/$R/history differs from the independent replay ($(jq -c . "$OUT/api-history-$k.json"))"
  log "API /combos/$R/history: $(jq length "$OUT/api-history-$k.json") points, equal to the independent replay step by step"
done
U_GOT=$(python3 -I "$CHK" "$URL" money "$UROUND" "$USER_PK:$UCLAIM_SIG" "$HOUSE_PK:$HU_SIG" | awk -v o="$USER_PK" '$3==o {print $13}')
P_GOT=$(python3 -I "$CHK" "$URL" money "$PROUND" "$USER_PK:$PCLAIM_SIG" "$HOUSE_PK:$HP_SIG" | awk -v o="$USER_PK" '$3==o {print $13}')
jq -c --arg u "$UROUND" --arg p "$PROUND" '.[] | select(.round == $u or .round == $p)' "$OUT/api-positions.json" | tee -a "$OUT/e2e.log" >&2
jq -e --arg r "$UROUND" --arg pay "$U_GOT" '.[] | select(.kind == "combo" and .round == $r and .side == "back" and .payout == $pay and .claimed == true and .index_id == null)' \
  "$OUT/api-positions.json" >/dev/null || die "/positions: user Back in $UROUND does not show payout $U_GOT, claimed"
jq -e --arg r "$PROUND" --arg pay "$P_GOT" '.[] | select(.kind == "combo" and .round == $r and .side == "fade" and .payout == $pay and .claimed == true)' \
  "$OUT/api-positions.json" >/dev/null || die "/positions: user Fade in $PROUND does not show payout $P_GOT, claimed"
log "API OK"

# ---------------------------------------------------------------- 8. health and end
check_alive
plain() { sed -E $'s/\x1b\\[[0-9;]*m//g' "$1"; }   # strip ANSI colours
F=$(plain "$OUT/keeper.log" | grep -cE "^[^ ]+ +(ERROR|WARN) " || true); S=$(grep -cE "$FEED_OK" "$OUT/keeper.log" || true)
H=$(plain "$OUT/house-bot.log" | grep -cE "^[^ ]+ +(ERROR|WARN) " || true)
log "keeper: $S steps with a confirmed post_feed, $F WARN/ERROR lines; house-bot: $H WARN/ERROR lines"
for k in keeper house user; do log "SOL $k: $(solana balance -k "$KEYS/shadow-devnet-$k.json" --url "$URL")"; done
if [ "$STOP_AT_END" = 1 ]; then
  kill "$KEEPER_PID" "$HOUSE_PID" "$API_PID"; log "stopped keeper, house-bot and api"
else
  log "left running: keeper pid=$KEEPER_PID house-bot pid=$HOUSE_PID api pid=$API_PID ($API); logs in $OUT"
fi
log "E2E COMBOS PASS user_round=$UROUND preset_round=$PROUND"
