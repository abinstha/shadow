"use client";

import Link from "next/link";
import { useEffect, useMemo, useState } from "react";
import { useParams } from "next/navigation";
import { Area, AreaChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { api } from "@/lib/api";
import { hhmm, usdShort } from "@/lib/comboView";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { shortKey } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { Avatars } from "../ui/Avatars";
import { Bar, SkRows } from "../ui/Skeleton";
import s from "./Trader.module.css";

const POLL_MS = STEP_SECS * 1000;

/** One trader, Cal.com profile style: who, equity, stance, equity chart, open combos they're in. */
export function TraderView() {
  const { pubkey: raw } = useParams<{ pubkey: string }>();
  const pubkey = decodeURIComponent(raw);
  const trader = usePoll(`trader:${pubkey}`, (sig) => api.trader(pubkey, sig), POLL_MS);
  const universe = usePoll("universe", (sig) => api.universe(sig), POLL_MS);
  const open = usePoll("combos:open", (sig) => api.combos("open", sig), POLL_MS);
  const history = usePoll(
    `trader-history:${pubkey}`,
    (sig) => {
      // Last 24 h: the API rejects ranges over 20,000 rows instead of cutting them.
      const to = Math.floor(Date.now() / 1000);
      return api.traderHistory(pubkey, to - 24 * 60 * 60, to, sig);
    },
    POLL_MS,
  );
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);

  const data = useMemo(() => (history.data ?? []).map((p) => ({ ts: p.ts, equity: Number(p.equity) / 1e6 })), [history.data]);
  const slot = universe.data?.find((u) => u.pubkey === pubkey)?.slot;
  const mine = slot === undefined ? [] : (open.data ?? []).filter((c) => c.members.includes(slot)).sort((a, b) => a.startTs - b.startTs);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(pubkey);
      setCopied(true);
    } catch {
      // clipboard blocked: the full address is in the button's title
    }
  };

  return (
    <div className={s.wrap}>
      <header className={s.head}>
        <Avatars keys={[pubkey]} max={1} />
        <div className={s.who}>
          <div className={s.label}>Trader</div>
          <button type="button" className={s.addr} onClick={copy} title={pubkey} aria-label={`Copy address ${pubkey}`}>
            <span className="addr">{shortKey(pubkey)}</span>
            <span className={s.copy}>{copied ? "Copied" : "Copy"}</span>
          </button>
        </div>
        <div className={s.equity}>
          <div className={s.label}>Equity</div>
          {trader.data ? <b className="n fade">{usdShort(Number(trader.data.equity) / 1e6)}</b> : trader.loading ? <Bar w={96} h={28} style={{ marginTop: 4, marginLeft: "auto" }} /> : <b className="n">—</b>}
        </div>
      </header>

      {(trader.error || history.error) && <p className={s.alert} role="alert">{trader.error ?? history.error}</p>}

      <div className={s.chips} aria-label="Positions">
        {!trader.data && trader.loading ? ASSETS.map((a) => <Bar key={a} w={84} h={26} />) : ASSETS.map((a, k) => {
          const x = (trader.data?.weightsBps[k] ?? 0) / 10_000;
          const flat = Math.abs(x) < 0.05;
          return (
            <span key={a} className={`${s.chip} ${flat ? "" : x > 0 ? s.up : s.dn}`}>
              {flat ? `${a} flat` : `${x > 0 ? "Long" : "Short"} ${a} ${Math.abs(x).toFixed(2)}×`}
            </span>
          );
        })}
      </div>

      <section className={s.panel} aria-label="Equity, last 24 hours">
        <h2>Equity <span>24h</span></h2>
        {data.length === 0 ? (
          history.loading ? <div className={s.chart}><Bar w="100%" h="100%" r={8} /></div> : <p className={s.none}>No history yet.</p>
        ) : (
          <div className={`${s.chart} reveal`} role="img" aria-label="Trader equity over the last 24 hours">
            <ResponsiveContainer width="100%" height="100%">
              <AreaChart data={data} margin={{ top: 6, right: 4, bottom: 0, left: 0 }}>
                <CartesianGrid stroke="var(--line)" vertical={false} />
                <XAxis dataKey="ts" type="number" domain={["dataMin", "dataMax"]} tickFormatter={hhmm} tick={{ fill: "var(--muted)", fontSize: 12 }} stroke="var(--line-2)" minTickGap={48} />
                <YAxis domain={["auto", "auto"]} tickFormatter={usdShort} tick={{ fill: "var(--muted)", fontSize: 12 }} stroke="var(--line-2)" width={56} />
                <Tooltip
                  isAnimationActive={false}
                  formatter={(v) => [usdShort(Number(v)), "Equity"]}
                  labelFormatter={(t) => hhmm(Number(t))}
                  contentStyle={{ background: "var(--card)", border: "1px solid var(--line-2)", borderRadius: 10, fontSize: 13 }}
                />
                <Area type="monotone" dataKey="equity" stroke="var(--strong)" strokeWidth={2} fill="var(--tile)" fillOpacity={0.6} dot={false} isAnimationActive={false} />
              </AreaChart>
            </ResponsiveContainer>
          </div>
        )}
      </section>

      <section className={s.panel} aria-label="Open combos">
        <h2>Open combos</h2>
        {mine.length === 0 ? (
          open.loading || universe.loading ? <div className={s.list}><SkRows n={2} className={s.skel} /></div> : <p className={s.none}>Not in any open combo yet.</p>
        ) : (
          <ul className={s.list}>
            {mine.map((c) => (
              <li key={c.round}>
                <Link href={`/combo/${c.round}`} className={`${s.item} fade`}>
                  <span className={s.itemName}>{c.name ?? "Custom combo"}</span>
                  <span className="muted n">{c.members.length} traders · {c.endTs - c.startTs > 0 ? `${(c.endTs - c.startTs) / 60}m` : ""}</span>
                  <span className={`${s.itemTime} n`}>{hhmm(c.startTs)}</span>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
