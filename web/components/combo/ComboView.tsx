"use client";

import Link from "next/link";
import { useRouter, useParams } from "next/navigation";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { PublicKey } from "@solana/web3.js";
import { api, type ComboSummary } from "@/lib/api";
import { avgWeights, hhmm, lean, mss, traderKeys } from "@/lib/comboView";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { groupValue, type GroupPoint } from "@/lib/groupHistory";
import { useComboOnChain, useCtx, useFeed } from "@/lib/useChain";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { Avatars } from "../ui/Avatars";
import { ClockIcon, Chevron, UsersIcon } from "../ui/icons";
import { Segmented } from "../ui/Segmented";
import { Bar } from "../ui/Skeleton";
import { useToast } from "../ui/Toast";
import { Call } from "./Call";
import { Chart } from "./Chart";
import { Tabs } from "./Tabs";
import s from "./Combo.module.css";

const POLL_MS = STEP_SECS * 1000;
const PAGE = 12;
const RANGES = [
  { value: 900, label: "15m" },
  { value: 3600, label: "1h" },
  { value: 14400, label: "4h" },
];
const ABOUT: Record<string, string> = {
  "Top 10": "The ten biggest accounts by open size.",
  "Top 5": "The five biggest accounts by open size.",
  "Biggest longs": "The ten most net-long traders right now.",
  "Biggest shorts": "The most net-short traders right now.",
};
const LAYOUT_KEY = "shadow.combo.layout";
const svg = { viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 2, strokeLinecap: "round", strokeLinejoin: "round", "aria-hidden": true } as const;
const LAYOUTS = [
  { value: "term" as const, ariaLabel: "Terminal", label: <svg {...svg}><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 4v16M15 4v16" /></svg> },
  { value: "card" as const, ariaLabel: "Card", label: <svg {...svg}><rect x="3" y="5" width="18" height="15" rx="2" /><path d="M3 10h18M8 3v4M16 3v4" /></svg> },
];

/** "Kathmandu · GMT+5:45" */
/** the page's three columns in grey while the round loads, so nothing jumps when it arrives */
function ComboSkeleton() {
  return (
    <div className={s.page} aria-busy="true" aria-label="Loading round">
      <div className={s.cal} aria-hidden="true">
        <div className={s.ev}>
          <Bar w={92} h={28} r={14} />
          <Bar w={56} h={12} style={{ marginTop: 18 }} />
          <Bar w="70%" h={22} style={{ marginTop: 8 }} />
          <Bar w="90%" style={{ marginTop: 12 }} />
          <div className={s.meta}>
            {[40, 110, 80, 150].map((w, i) => (
              <div key={i}><Bar w={16} h={16} r={8} /><Bar w={w} /></div>
            ))}
          </div>
        </div>
        <div className={s.center}>
          <div className={s.ch}><Bar w="45%" h={16} /></div>
          <div className={s.chart}><Bar w="100%" h={380} r={8} /></div>
        </div>
        <div className={s.call}>
          <Bar w={84} h={16} style={{ marginBottom: 6 }} />
          <Bar w="100%" h={44} r={10} />
          <Bar w="100%" h={44} r={10} />
          <Bar w="100%" h={44} r={10} />
          <Bar w="100%" h={44} r={10} style={{ marginTop: 10 }} />
        </div>
      </div>
    </div>
  );
}

/** "1m", "30s" */
const dur = (secs: number) => (secs % 60 === 0 ? `${secs / 60}m` : `${secs}s`);

const Row = ({ icon, children }: { icon: ReactNode; children: ReactNode }) => (
  <div>
    {icon}
    <span>{children}</span>
  </div>
);
const Icon = ({ d }: { d: string }) => (
  <svg className={s.i} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={d} /></svg>
);

/** /combo/[round]: the Cal.com-style terminal. Event | chart and tables | your call. */
export function ComboView() {
  const params = useParams<{ round: string }>();
  const raw = decodeURIComponent(params.round);
  const key = useMemo(() => {
    try {
      return new PublicKey(raw).toBase58();
    } catch {
      return null;
    }
  }, [raw]);
  const router = useRouter();
  const toast = useToast();
  const ctx = useCtx();
  const now = useNow();
  const chain = useComboOnChain(key);
  const feed = useFeed();
  const summary = usePoll(key ? `combo-api:${key}` : null, (sig) => api.combo(key ?? "", sig), POLL_MS);
  const history = usePoll(key ? `combo-history:${key}` : null, (sig) => api.comboHistory(key ?? "", sig), POLL_MS);
  const universe = usePoll("universe", (sig) => api.universe(sig), POLL_MS);
  const open = usePoll("combos:open", (sig) => api.combos("open", sig), POLL_MS);
  const live = usePoll("combos:live", (sig) => api.combos("live", sig), POLL_MS);
  const settled = usePoll("combos:settled", (sig) => api.combos("settled", sig), POLL_MS);
  const [range, setRange] = useState(3600);
  const [layout, setLayout] = useState<"term" | "card">("term");
  const [page, setPage] = useState<number | null>(null);
  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- localStorage only exists on the client
    if (localStorage.getItem(LAYOUT_KEY) === "card") setLayout("card");
  }, []);
  const pickLayout = (l: "term" | "card") => {
    setLayout(l);
    localStorage.setItem(LAYOUT_KEY, l);
  };
  const copyLink = () => {
    void navigator.clipboard.writeText(location.href).then(() => toast({ title: "Link copied", tone: "ok" }));
  };

  const round = chain.data?.round ?? null;
  const owner = ctx?.wallet.publicKey ?? null;
  const mine = owner ? (chain.data?.positions ?? []).filter((p) => p.owner.equals(owner)) : [];
  const sameEpoch = round !== null && feed.data != null && feed.data.universeEpoch === round.universeEpoch;
  const pks = round && sameEpoch ? round.members.map((slot) => feed.data?.universe[slot]?.toBase58()) : [];
  const pre = round?.status === "open";

  // before start: members' equity over the chosen range
  const known = pks.filter((p): p is string => !!p);
  const group = usePoll(
    pre && known.length > 0 ? `group:${key}:${range}` : null,
    async (sig) => {
      const to = Math.floor(Date.now() / 1000);
      const all = await Promise.all(known.map((pk) => api.traderHistory(pk, to - range, to, sig)));
      return groupValue(all);
    },
    POLL_MS,
  );

  const replay = useMemo((): GroupPoint[] => (history.data ?? []).map((p) => ({ ts: p.ts, pct: (Number(p.value) / 1e9 - 1) * 100 })), [history.data]);

  // this combo's other rounds: same preset name, or same members for a player's combo
  const siblings = useMemo(() => {
    const me = summary.data;
    if (!me) return [];
    const mk = me.members.join("-");
    const all: ComboSummary[] = [...(open.data ?? []), ...(live.data ?? []), ...(settled.data ?? [])];
    const seen = new Set<string>();
    return all
      .filter((c) => (me.name !== null ? c.name === me.name : c.name === null && c.members.join("-") === mk))
      .filter((c) => !seen.has(c.round) && seen.add(c.round))
      .sort((a, b) => a.startTs - b.startTs);
  }, [summary.data, open.data, live.data, settled.data]);
  const at = siblings.findIndex((c) => c.round === key);
  const go = (c: ComboSummary | undefined) => c && router.push(`/combo/${c.round}`);

  if (key === null) return <p className={s.msg}>Not a valid round address.</p>;
  if (!round && (chain.error || chain.data)) {
    return (
      <p className={s.msg} role={chain.error ? "alert" : undefined}>
        {chain.error ? `Couldn't load round: ${chain.error}` : "No round at this address."}
      </p>
    );
  }
  if (!round) return <ComboSkeleton />;

  const name = summary.data?.name ?? "Custom combo";
  const n = round.members.length;
  const mins = Math.round((round.endTs - round.startTs) / 60);
  const w = avgWeights(round.members, sameEpoch ? universe.data : undefined);
  const lc = sameEpoch ? lean(w) : null;
  const status =
    now === null ? "…" : round.status === "settled" ? "Ended" : round.status === "live" ? `Live · ${mss(round.endTs - now)} left` : now < round.startTs ? `Closes in ${mss(round.startTs - now)}` : "Starting…";
  const first = Math.max(0, Math.min(at < 0 ? 0 : Math.floor(at / PAGE), Math.floor(Math.max(siblings.length - 1, 0) / PAGE)));
  const pg = page ?? first;
  const tiles = siblings.slice(pg * PAGE, pg * PAGE + PAGE);
  const day = new Date(round.startTs * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric" });

  const points = pre ? (group.data ?? []) : replay;
  const to = Math.floor(Math.min(now ?? round.startTs, round.startTs));
  const chartFrom = pre ? to - range : round.startTs;
  const stepCount = Math.max(1, Math.round((round.endTs - round.startTs) / STEP_SECS));

  const elapsed = round.status === "settled" ? stepCount : round.status === "live" && now !== null ? Math.min(stepCount, Math.max(0, Math.floor((now - round.startTs) / STEP_SECS))) : 0;

  return (
    <div className={`${s.page} fade`} data-layout={layout}>
      <nav className={s.crumb} aria-label="Breadcrumb">
        <Link href="/explore">Explore</Link>
        <Chevron aria-hidden="true" />
        <span aria-current="page">{name}</span>
      </nav>
      <div className={s.views}>
        <button type="button" className={s.icon} aria-label="Copy link" title="Copy link" onClick={copyLink}>
          <svg {...svg}><path d="M10 13a5 5 0 007 0l3-3a5 5 0 00-7-7l-1 1M14 11a5 5 0 00-7 0l-3 3a5 5 0 007 7l1-1" /></svg>
        </button>
        <Segmented label="Layout" value={layout} onChange={pickLayout} options={LAYOUTS} />
      </div>

      <div className={s.cal}>
        <div className={s.ev}>
          <Avatars keys={traderKeys(round.members, sameEpoch ? universe.data : undefined)} max={6} label={`${n} traders`} />
          <div className={s.team}>Combo</div>
          <h1>{name}</h1>
          <p>{summary.data?.name ? (ABOUT[summary.data.name] ?? `${n} traders.`) : `${n} traders picked by a player.`}</p>
          <div className={s.meta}>
            <Row icon={<ClockIcon className={s.i} />}><span className={s.pill}>{mins}m</span></Row>
            <Row icon={<Icon d="M6 2h12M6 22h12M7 2c0 6 10 6 10 10S7 16 7 22M17 2c0 6-10 6-10 10s10 4 10 10" />}><span className="n">{status}</span></Row>
            <Row icon={<Icon d="M4 7l6 6 4-4 6 8" />}>
              {lc ? (
                <>
                  <span className={lc.long ? "up" : "dn"}>{lc.long ? "Long" : "Short"}</span> {lc.asset} {(Math.abs(w[ASSETS.indexOf(lc.asset)]) / 10_000).toFixed(1)}×
                </>
              ) : (
                "Flat"
              )}
            </Row>
            <Row icon={<UsersIcon className={s.i} />}>{n} traders · Solana devnet</Row>
          </div>
          {siblings.length > 1 && (
            <div className={s.mini}>
              <div className={s.mh}>
                <b>Rounds <span>{day}</span></b>
                <div className={s.arrows}>
                  <button type="button" aria-label="Earlier rounds" disabled={pg === 0} onClick={() => setPage(pg - 1)}><Chevron style={{ transform: "scaleX(-1)" }} /></button>
                  <button type="button" aria-label="Later rounds" disabled={(pg + 1) * PAGE >= siblings.length} onClick={() => setPage(pg + 1)}><Chevron /></button>
                </div>
              </div>
              <div className={s.days}>
                {tiles.map((c) => (
                  <Link
                    key={c.round}
                    href={`/combo/${c.round}`}
                    className={`${s.day} ${c.status === "open" ? s.open : ""} ${c.status === "live" ? s.live : ""}`}
                    aria-current={c.round === key ? "true" : undefined}
                    aria-label={`${hhmm(c.startTs)} ${c.status}`}
                  >
                    {hhmm(c.startTs)}
                  </Link>
                ))}
              </div>
            </div>
          )}
        </div>

        <div className={s.center}>
          <div className={s.ch}>
            <h2>{name} value <span>{hhmm(round.startTs)} – {hhmm(round.endTs)}</span></h2>
            {pre && <Segmented label="Range" value={range} onChange={setRange} options={RANGES} />}
            <div className={s.arrows}>
              <button type="button" aria-label="Previous round" disabled={at <= 0} onClick={() => go(siblings[at - 1])}><Chevron style={{ transform: "scaleX(-1)" }} /></button>
              <button type="button" aria-label="Next round" disabled={at < 0 || at >= siblings.length - 1} onClick={() => go(siblings[at + 1])}><Chevron /></button>
            </div>
          </div>
          <div className={s.chart}>
            {points.length > 1 ? (
              <Chart
                points={points}
                from={chartFrom}
                to={round.endTs}
                shade={pre ? [round.startTs, round.endTs] : undefined}
                label={pre ? `${name} value before the round` : `${name} value during the round`}
              />
            ) : history.loading || group.loading ? (
              <Bar w="100%" h={380} r={8} />
            ) : (
              <div className={s.nodata}>{pre ? "No data yet" : round.status === "live" ? "First step soon" : round.refundOnly ? "Refunded · no replay" : "No replay data"}</div>
            )}
            {(history.error || group.error) && <p className={s.err} role="alert">{history.error ?? group.error}</p>}
          </div>
          <div className={s.onlyCard}>
            <div className={s.steps}>
              <div className={s.sh}><b>This round</b><span>{stepCount} × {dur(STEP_SECS)}</span></div>
              <div className={s.g} role="img" aria-label={`${elapsed} of ${stepCount} steps elapsed`}>
                {Array.from({ length: stepCount }, (_, i) => (
                  <span key={i} className={i < elapsed ? s.done : undefined}>{mss((i + 1) * STEP_SECS)}</span>
                ))}
              </div>
            </div>
          </div>
        </div>

        <Call round={round} summary={summary.data} mine={mine} now={now} />
        <Tabs round={round} traderKeys={pks} universe={sameEpoch ? universe.data : undefined} mine={mine} owner={owner !== null} />
      </div>
      {(chain.error || summary.error) && <p className={s.err} role="alert">{chain.error ?? summary.error}</p>}
    </div>
  );
}
