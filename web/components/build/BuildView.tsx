"use client";

import Link from "next/link";
import { useMemo, useRef, useState } from "react";
import { api, type UniverseTrader } from "@/lib/api";
import { COMBO_MAX_MEMBERS, COMBO_MIN_MEMBERS } from "@/lib/combo";
import { avgWeights, usdShort } from "@/lib/comboView";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { useFeed } from "@/lib/useChain";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { Avatars } from "../ui/Avatars";
import { Button } from "../ui/Button";
import { Segmented } from "../ui/Segmented";
import { SkRows } from "../ui/Skeleton";
import { Schedule } from "./Schedule";
import s from "./Build.module.css";

export type TraderRow = { slot: number; pubkey: string; stats: UniverseTrader | null };
type Filter = "all" | "long" | "short";

/** /combo/new: step 1 picks 5-10 traders, step 2 schedules the round and places the first bet. */
export function BuildView() {
  const now = useNow();
  const feed = useFeed();
  const universe = usePoll("universe", (sig) => api.universe(sig), STEP_SECS * 1000);
  const open = usePoll("combos:open", (sig) => api.combos("open", sig), STEP_SECS * 1000);
  const [picked, setPicked] = useState<number[]>([]);
  const [filter, setFilter] = useState<Filter>("all");
  const [step, setStep] = useState<1 | 2>(1);
  const top = useRef<HTMLDivElement>(null);

  // The Feed account on devnet decides slot -> trader; the API only adds stats.
  const { rows, mismatch } = useMemo(() => {
    const bySlot = new Map((universe.data ?? []).map((t) => [t.slot, t]));
    const bad: number[] = [];
    const out: TraderRow[] = (feed.data?.universe ?? []).map((pk, slot) => {
      const key = pk.toBase58();
      const t = bySlot.get(slot);
      if (t && t.pubkey !== key) bad.push(slot);
      return { slot, pubkey: key, stats: t && t.pubkey === key ? t : null };
    });
    return { rows: out, mismatch: bad };
  }, [feed.data, universe.data]);

  const net = (r: TraderRow) => (r.stats ? r.stats.weightsBps[0] + r.stats.weightsBps[1] + r.stats.weightsBps[2] : 0);
  const shown = rows.filter((r) => filter === "all" || (filter === "long" ? net(r) > 0 : net(r) < 0));
  const full = picked.length >= COMBO_MAX_MEMBERS;
  const enough = picked.length >= COMBO_MIN_MEMBERS;
  const toggle = (slot: number) =>
    setPicked((p) => (p.includes(slot) ? p.filter((x) => x !== slot) : p.length >= COMBO_MAX_MEMBERS ? p : [...p, slot].sort((a, b) => a - b)));
  const keys = picked.map((sl) => rows.find((r) => r.slot === sl)?.pubkey ?? `slot-${sl}`);
  const w = avgWeights(picked, universe.data);
  const go = (n: 1 | 2) => {
    setStep(n);
    top.current?.scrollIntoView({ behavior: "auto", block: "start" });
  };
  const loading = feed.loading || (universe.loading && !universe.data);

  return (
    <div ref={top} className={s.wrap}>
      <div className={s.label}>Build a combo</div>
      <h1 className={s.h1}>{step === 1 ? "Pick traders" : "Pick a time"}</h1>
      <p className={s.sub}>{step === 1 ? `${COMBO_MIN_MEMBERS} to ${COMBO_MAX_MEMBERS} of the top 20 Phoenix traders.` : "Time, side, stake."}</p>
      <nav aria-label="Steps" className={s.steps}>
        <button type="button" aria-current={step === 1 ? "step" : undefined} onClick={() => go(1)}>{step === 2 ? "← " : ""}1 · Traders</button>
        <button type="button" aria-current={step === 2 ? "step" : undefined} disabled={!enough} onClick={() => go(2)}>2 · Schedule</button>
      </nav>

      <div hidden={step !== 1} className={s.panel}>
        <div className={s.tools}>
          <Segmented<Filter>
            label="Show traders"
            value={filter}
            onChange={setFilter}
            options={[
              { value: "all", label: `All ${rows.length || ""}`.trim() },
              { value: "long", label: "Net long" },
              { value: "short", label: "Net short" },
            ]}
          />
          <span className={`${s.count} n`}>{picked.length} picked</span>
        </div>

        {feed.error && <p className={s.alert}>Couldn&apos;t load traders: {feed.error}</p>}
        {feed.data === null && <p className={s.alert}>Combos aren&apos;t set up on devnet yet.</p>}
        {universe.error && <p className={s.alert}>Stats unavailable. You can still pick traders.</p>}
        {mismatch.length > 0 && <p className={s.alert}>Some stats are hidden. They don&apos;t match the on-chain list.</p>}

        <div className={s.list} role="list" aria-label="Top 20 traders" aria-busy={loading || undefined}>
          {loading && <SkRows n={5} className={s.skel} avatar />}
          {shown.map((r) => {
            const on = picked.includes(r.slot);
            const inactive = r.stats?.equity === null;
            return (
              <label key={r.slot} className={`${s.row} fade`} data-on={on || undefined} data-off={(!on && full) || undefined} role="listitem">
                <span className={s.who}>
                  <Avatars keys={[r.pubkey]} />
                  <span>
                    <Link href={`/trader/${r.pubkey}`} className="addr" title={r.pubkey} onClick={(e) => e.stopPropagation()}>
                      {r.pubkey.slice(0, 4)}…{r.pubkey.slice(-4)}
                    </Link>
                    <small>#{r.slot + 1}{inactive ? " · idle" : ""}</small>
                  </span>
                </span>
                <span className={s.chips}>
                  {ASSETS.map((a, k) => ({ a, x: (r.stats?.weightsBps[k] ?? 0) / 10_000 }))
                    .filter(({ x }) => Math.abs(x) >= 0.05) /* flat legs are noise; only show real positions */
                    .map(({ a, x }) => (
                      <span key={a} className={`${s.chip} ${x > 0 ? s.up : s.dn}`}>
                        {a} {x > 0 ? "+" : "−"}{Math.abs(x).toFixed(2)}×
                      </span>
                    ))}
                </span>
                <span className={`${s.eq} n`}>{r.stats?.equity == null ? "—" : usdShort(Number(r.stats.equity) / 1e6)}</span>
                <input type="checkbox" className={s.cb} checked={on} disabled={!on && full} onChange={() => toggle(r.slot)} aria-label={`Pick trader ${r.pubkey}`} />
              </label>
            );
          })}
          {!loading && rows.length > 0 && shown.length === 0 && <p className={s.none}>No traders match.</p>}
        </div>

        {/* docked to the list: hidden until the first pick, then sticks to the bottom while the list scrolls */}
        <div className={s.foot} data-hide={picked.length === 0 || undefined} inert={picked.length === 0}>
          <Avatars keys={keys} max={6} />
          <span className={`${s.count} n`} aria-live="polite">
            <b>{picked.length} picked</b>
            <span className={s.hint}> · {!enough ? `Pick ${COMBO_MIN_MEMBERS - picked.length} more` : full ? "Max reached" : `Up to ${COMBO_MAX_MEMBERS - picked.length} more`}</span>
          </span>
          <Button className={s.go} disabled={!enough} onClick={() => go(2)}>Continue</Button>
        </div>
      </div>

      <div hidden={step !== 2} className={s.panel}>
        <Schedule picked={picked} keys={keys} w={w} now={now} open={open.data} feedReady={feed.data != null} />
      </div>
    </div>
  );
}
