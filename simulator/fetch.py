import json, sys, time, urllib.request
DAYS = 90
end = int(time.time() // 86400) * 86400 * 1000  # last UTC midnight
start = end - DAYS * 86400 * 1000
for sym in ["SOLUSDT", "BTCUSDT", "ETHUSDT"]:
    rows = []
    t = start
    while t < end:
        url = f"https://data-api.binance.vision/api/v3/klines?symbol={sym}&interval=1m&startTime={t}&limit=1000"
        for attempt in range(5):
            try:
                with urllib.request.urlopen(url, timeout=20) as r:
                    data = json.load(r)
                break
            except Exception as e:
                time.sleep(1 + attempt)
        else:
            sys.exit(f"fetch failed {sym} {t}")
        if not data:
            break
        for k in data:
            if k[0] < end:
                rows.append((k[0], k[4]))
        t = data[-1][0] + 60000
        time.sleep(0.05)
    with open(f"{sys.argv[1]}/{sym}.csv", "w") as f:
        for ts, c in rows:
            f.write(f"{ts},{c}\n")
    print(sym, len(rows))
