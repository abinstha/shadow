"use client";

import Link from "next/link";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, type ComboSummary, type Weights } from "@/lib/api";
import { avgWeights, equityUsd, groupCombos, mss, stanceText, traderKeys } from "@/lib/comboView";
import { COMBO_MAX_MEMBERS, COMBO_MIN_MEMBERS } from "@/lib/combo";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { formatUsdc } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { BetOverlay } from "../BetOverlay";
import { Avatars } from "../ui/Avatars";
import { Button } from "../ui/Button";
import { Chevron } from "../ui/icons";
import { Bar } from "../ui/Skeleton";
import s from "./Explore.module.css";

type Row = { next: ComboSummary; w: Weights; equity: number; stance: string; keys: string[]; title: string; pool: bigint };

/** The browse tiles; each opens a filtered view. `pick` finishes the "Build your own" line there. */
const CATS: { id: string; label: string; glyph: string; color: string; pick: string; test: (r: Row) => boolean }[] = [
  { id: "presets", label: "Presets", glyph: "★", color: "var(--strong)", pick: "of the top 20", test: (r) => r.next.name !== null },
  { id: "long", label: "Net long", glyph: "▲", color: "var(--back)", pick: "that lean long", test: (r) => r.w[0] + r.w[1] + r.w[2] > 0 },
  { id: "short", label: "Net short", glyph: "▼", color: "var(--fade)", pick: "that lean short", test: (r) => r.w[0] + r.w[1] + r.w[2] < 0 },
  { id: "btc", label: "BTC heavy", glyph: "₿", color: "#f2b544", pick: "heavy on BTC", test: (r) => Math.abs(r.w[1]) >= 10_000 },
  { id: "whale", label: "Whale money", glyph: "$", color: "#7fb2ff", pick: "with the biggest accounts", test: (r) => r.equity >= 1e6 },
  { id: "players", label: "By players", glyph: "◎", color: "#b9a3ff", pick: "of the top 20", test: (r) => r.next.name === null },
];

/** Wrap the first case-insensitive match of q in <mark>. */
function hl(text: string, q: string): ReactNode {
  const i = q ? text.toLowerCase().indexOf(q) : -1;
  if (i < 0) return text;
  return (
    <>
      {text.slice(0, i)}
      <mark>{text.slice(i, i + q.length)}</mark>
      {text.slice(i + q.length)}
    </>
  );
}

/** A horizontally scrolling row with ← → buttons. */
function Rail({ title, sub, children, kind = "cards" }: { title: string; sub?: string; children: ReactNode; kind?: "cards" | "tiles" | "live" }) {
  const ref = useRef<HTMLDivElement>(null);
  const [edge, setEdge] = useState({ s: true, e: true }); // at the start / at the end
  const sync = () => {
    const el = ref.current;
    if (!el) return;
    const next = { s: el.scrollLeft <= 1, e: el.scrollLeft + el.clientWidth >= el.scrollWidth - 1 };
    setEdge((p) => (p.s === next.s && p.e === next.e ? p : next));
  };
  useEffect(sync);
  useEffect(() => {
    addEventListener("resize", sync);
    return () => removeEventListener("resize", sync);
  }, []);
  const scroll = (dir: number) => {
    const el = ref.current;
    if (!el) return;
    el.scrollBy({ left: dir * el.clientWidth * 0.8, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  };
  return (
    <>
      <div className={s.rowhead}>
        <h2>{title}</h2>
        {sub && <span>{sub}</span>}
        <div className={s.arrows}>
          <button type="button" disabled={edge.s} onClick={() => scroll(-1)} aria-label={`Scroll ${title} left`}>←</button>
          <button type="button" disabled={edge.e} onClick={() => scroll(1)} aria-label={`Scroll ${title} right`}>→</button>
        </div>
      </div>
      <div ref={ref} onScroll={sync} className={`${s.rail} ${s[kind]}`}>{children}</div>
    </>
  );
}

// ponytail: the API has no "opened at" time, so the ring drains over the last round-length before the start and stays full before that
const R = 24;
const CIRC = 2 * Math.PI * R;
function Ring({ frac, label }: { frac: number; label: string }) {
  return (
    <span className={s.ring} role="img" aria-label={`Starts in ${label}`}>
      <svg viewBox="0 0 56 56" aria-hidden="true">
        <circle cx="28" cy="28" r={R} />
        <circle cx="28" cy="28" r={R} strokeDasharray={CIRC} strokeDashoffset={CIRC * (1 - frac)} />
      </svg>
      <b className="n" aria-hidden="true">{label}</b>
    </span>
  );
}

/** A ticket: countdown ring, name, stance, a torn edge, then pool and Bet. The whole card opens the round. */
function Card({ r, now, q, onBet }: { r: Row; now: number | null; q: string; onBet: (c: ComboSummary) => void }) {
  // the stance sentence is gone from the card, so say why a stance or address search matched
  const hit = q && !r.title.toLowerCase().includes(q) && !r.stance.toLowerCase().includes(q) ? r.keys.find((k) => k.toLowerCase().includes(q)) : undefined;
  const at = hit ? hit.toLowerCase().indexOf(q) : -1;
  const chips = ASSETS.map((a, i) => ({ a, v: r.w[i] / 10_000 }))
    .filter((c) => Math.abs(c.v) >= 0.05)
    .sort((x, y) => Math.abs(y.v) - Math.abs(x.v))
    .slice(0, 2);
  const len = r.next.endTs - r.next.startTs;
  const left = now === null ? null : r.next.startTs - now;
  return (
    <article className={`${s.tk} fade`}>
      <div className={s.tkTop}>
        <Ring frac={left === null ? 1 : Math.min(1, Math.max(0, left / len))} label={left === null ? "…" : left > 0 ? mss(left) : "Now"} />
        <div className={s.who}>
          <h3><Link href={`/combo/${r.next.round}`} className={s.stretch}>{hl(r.title, q)}</Link></h3>
          <span className={s.meta}>{r.keys.length} traders · {Math.round(len / 60)}m round</span>
        </div>
      </div>
      <div className={`${s.chips} ${s.tkMid}`}>
        {hit ? (
          <span className={s.hit}>Includes <span className="addr">{hl(`${at > 4 ? "…" : ""}${hit.slice(Math.max(0, at - 4), at + q.length + 4)}…`, q)}</span></span>
        ) : (
          chips.map((c) => (
            <span key={c.a} className={`${s.chip} ${c.v > 0 ? s.up : s.dn}`}>{c.v > 0 ? "▲" : "▼"} {c.a} {Math.abs(c.v).toFixed(1)}×</span>
          ))
        )}
      </div>
      <div className={s.perf} aria-hidden="true" />
      <div className={s.tkBot}>
        <span className={s.pool}>Pool<b className="n">{r.pool === 0n ? "Be first" : formatUsdc(r.pool)}</b></span>
        <Button className={s.bet} onClick={() => onBet(r.next)} aria-label={`Bet on ${r.title}`}>Bet</Button>
      </div>
    </article>
  );
}

export function ExploreView() {
  const now = useNow();
  const open = usePoll("combos:open", (sig) => api.combos("open", sig), STEP_SECS * 1000);
  const live = usePoll("combos:live", (sig) => api.combos("live", sig), STEP_SECS * 1000);
  const universe = usePoll("universe", (sig) => api.universe(sig), STEP_SECS * 1000);
  const [query, setQuery] = useState("");
  const [catId, setCatId] = useState<string | null>(null); // a browse tile opened its filtered view
  const head = useRef<HTMLHeadingElement>(null);
  const [moved, setMoved] = useState(0); // bumps when a click swaps the view, to move focus after render
  const [betOn, setBetOn] = useState<ComboSummary | null>(null); // the round in the bet overlay
  const q = query.trim().toLowerCase();

  // grouping only changes when a round starts, so key it on the minute
  const minute = now === null ? null : Math.floor(now / 60);
  const rows: Row[] = useMemo(
    () =>
      groupCombos(open.data, minute === null ? null : minute * 60).map(({ next }) => {
        const w = avgWeights(next.members, universe.data);
        return {
          next,
          w,
          equity: equityUsd(next.members, universe.data),
          stance: stanceText(w),
          keys: traderKeys(next.members, universe.data),
          title: next.name ?? "Custom combo",
          pool: next.backTotal + next.fadeTotal,
        };
      }),
    [open.data, universe.data, minute],
  );

  const cat = CATS.find((c) => c.id === catId) ?? null;
  const searching = q !== "" || cat !== null;
  const matches = (r: Row) => !q || r.title.toLowerCase().includes(q) || r.stance.toLowerCase().includes(q) || r.keys.some((k) => k.toLowerCase().includes(q));
  const results = rows.filter((r) => (!cat || cat.test(r)) && matches(r));
  const backed = [...rows].sort((a, b) => (b.pool > a.pool ? 1 : b.pool < a.pool ? -1 : a.next.startTs - b.next.startTs));
  const players = rows.filter((r) => r.next.name === null).sort((a, b) => b.next.startTs - a.next.startTs);
  const anyPool = rows.some((r) => r.pool > 0n);
  // the view swaps under the click, so move focus to the new heading instead of losing it
  const go = (id: string | null) => {
    setQuery("");
    setCatId(id);
    setMoved((m) => m + 1);
  };
  useEffect(() => {
    if (!moved) return;
    scrollTo({ top: 0 });
    head.current?.focus({ preventScroll: true });
  }, [moved]);
  const tile = (c: (typeof CATS)[number], small = false) => {
    const k = rows.filter(c.test).length;
    return (
      <button key={c.id} type="button" className={`${s.cat} ${small ? s.small : ""}`} onClick={() => go(c.id)}>
        <span className={s.art} style={{ "--c": c.color } as React.CSSProperties} aria-hidden="true">
          <span>{c.glyph}</span>
        </span>
        <span className={s.lab}>
          <b>{c.label}</b>
          {open.data ? <small className="fade">{k} combo{k === 1 ? "" : "s"} →</small> : <Bar w={64} h={10} style={{ marginTop: 5 }} />}
        </span>
      </button>
    );
  };
  const n = results.length;
  const heading = cat?.label ?? "Search";
  const sub = !open.data ? <Bar w={140} h={12} style={{ marginTop: 4 }} /> : q ? `${n} ${n === 1 ? "match" : "matches"} for “${query.trim()}”` : `${n} combo${n === 1 ? "" : "s"} starting soon`;

  // Esc leaves the filtered view (the bet overlay handles its own Esc)
  useEffect(() => {
    if (!searching || betOn) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && go(null);
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [searching, betOn]);

  return (
    <section className={s.wrap} aria-labelledby="explore-h">
      <div className={s.top}>
        {searching ? (
          <div className="fade">
            <nav className={s.crumb} aria-label="Breadcrumb">
              <button type="button" onClick={() => go(null)}>Explore</button>
              <Chevron className={s.sep} aria-hidden="true" />
              <span aria-current="page">{heading}</span>
            </nav>
            <h1 id="explore-h" ref={head} tabIndex={-1}>{heading}</h1>
            <p className={s.sub} aria-live="polite">{sub}</p>
          </div>
        ) : (
          <h1 id="explore-h" ref={head} tabIndex={-1}>Explore</h1>
        )}
        <label className={s.search}>
          <span className="sr-only">Search combos or traders</span>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-3.5-3.5" /></svg>
          <input type="search" placeholder="Search combos or traders" value={query} onChange={(e) => setQuery(e.target.value)} autoComplete="off" />
        </label>
      </div>

      {open.error && !open.data && <p className={s.none}>Couldn&apos;t load combos: {open.error}</p>}

      {!searching && (
        <div className="rise">
          {live.data && live.data.length > 0 && (
            <Rail title="Live now" kind="live">
              {live.data.map((c) => (
                <Link key={c.round} href={`/combo/${c.round}`} className={s.liveItem}>
                  <Avatars keys={traderKeys(c.members, universe.data)} max={3} />
                  <span className={s.liveName}>{c.name ?? "Custom combo"}</span>
                  <span className={s.liveLeft}>{now === null ? "…" : `${mss(c.endTs - now)} left`}</span>
                </Link>
              ))}
            </Rail>
          )}

          <Rail title="Browse" kind="tiles">
            {CATS.map((c) => tile(c))}
          </Rail>

          <Rail title="Most backed" sub={anyPool ? undefined : "Soonest first"}>
            {!open.data ? <Skeletons /> : backed.map((r) => <Card key={r.next.round} r={r} now={now} q="" onBet={setBetOn} />)}
          </Rail>

          <Rail title="Opened by players">
            {!open.data ? (
              <Skeletons />
            ) : players.length ? (
              players.map((r) => <Card key={r.next.round} r={r} now={now} q="" onBet={setBetOn} />)
            ) : (
              <BuildCard title="Build the first one" text={`No player combos yet. Pick ${COMBO_MIN_MEMBERS}–${COMBO_MAX_MEMBERS} traders of the top 20.`} />
            )}
          </Rail>
        </div>
      )}

      {searching && (
        <div className="rise">
          <div className={s.grid}>
            {open.data ? results.map((r) => <Card key={r.next.round} r={r} now={now} q={q} onBet={setBetOn} />) : <Skeletons />}
            {/* few results: fill the row with the next step instead of empty space */}
            {open.data && results.length < 4 && (
              <BuildCard title="Build your own" text={`Pick ${COMBO_MIN_MEMBERS}–${COMBO_MAX_MEMBERS} traders ${cat?.pick ?? "of the top 20"}.`} />
            )}
          </div>
          <Rail title="More to explore" kind="tiles">
            {CATS.filter((c) => c.id !== catId).map((c) => tile(c, true))}
          </Rail>
        </div>
      )}

      {betOn && (
        // live totals while it is still open; the last copy once it starts, so a placed bet stays on screen
        <BetOverlay target={open.data?.find((c) => c.round === betOn.round) ?? betOn} now={now} universe={universe.data} onClose={() => setBetOn(null)} />
      )}
    </section>
  );
}

/** dashed "+" card that links to the builder, sized like a ticket card so a rail row stays even */
function BuildCard({ title, text }: { title: string; text: string }) {
  return (
    <Link href="/combo/new" className={`${s.ghost} fade`}>
      <span className={s.plus} aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round"><path d="M12 5v14M5 12h14" /></svg>
      </span>
      <b>{title}</b>
      <span>{text}</span>
    </Link>
  );
}

/** placeholder cards drawn with the real card's layout so nothing shifts when combos arrive */
function Skeletons() {
  return [0, 1, 2, 3].map((i) => (
    <div key={i} className={s.tk} aria-hidden="true">
      <div className={s.tkTop}>
        <Bar w={72} h={72} r={36} />
        <div className={s.who}><Bar w="62%" h={23} style={{ marginBlock: 1 }} /><Bar w="80%" h={10} style={{ marginTop: 7 }} /></div>
      </div>
      <div className={`${s.chips} ${s.tkMid}`}><Bar w={76} h={25} r={12} /><Bar w={68} h={25} r={12} /></div>
      <div className={s.perf} />
      <div className={s.tkBot}><div><Bar w={30} h={10} style={{ marginBlock: 3 }} /><Bar w={84} h={14} style={{ marginTop: 3 }} /></div><Bar w={66} h={44} r={10} /></div>
    </div>
  ));
}
