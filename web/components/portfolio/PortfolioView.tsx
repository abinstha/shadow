"use client";

import Link from "next/link";
import { useRef, useState, type KeyboardEvent } from "react";
import { useWalletModal } from "@solana/wallet-adapter-react-ui";
import { api } from "@/lib/api";
import { hhmm, mss } from "@/lib/comboView";
import { STEP_SECS } from "@/lib/config";
import { USDC_DECIMALS, formatFixed, formatUsdc } from "@/lib/format";
import { claimMany, positionClaimAmount, type ClaimItem } from "@/lib/program";
import { bumpChainVersion } from "@/lib/refresh";
import type { Side } from "@/lib/shadowMath";
import { explorerTxUrl } from "@/lib/solana";
import { useCtx, useMyComboPositions, useMyPositions, useUsdcBalance } from "@/lib/useChain";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { Button } from "../ui/Button";
import { Bar, SkRows } from "../ui/Skeleton";
import { useToast } from "../ui/Toast";
import s from "./Portfolio.module.css";

type Tab = "live" | "open" | "settled";
type Row = {
  key: string;
  href: string | null;
  title: string;
  traders: number | null;
  startTs: number;
  endTs: number;
  side: Side;
  amount: bigint;
  status: Tab | "missing";
  refundOnly: boolean;
  /** settled: what a claim pays */
  payout: bigint | null;
  /** live: what it would pay at the latest replay step */
  worth: bigint | null;
  claimed: boolean;
  item: ClaimItem;
};
const TABS: { value: Tab; label: string; none: string }[] = [
  { value: "live", label: "Live", none: "No live bets." },
  { value: "open", label: "Upcoming", none: "No upcoming bets." },
  { value: "settled", label: "Ended", none: "No ended bets yet." },
];
const amt = (v: bigint) => formatFixed(v, USDC_DECIMALS, 2);
const signed = (v: bigint) => `${v > 0n ? "+" : v < 0n ? "−" : ""}${amt(v < 0n ? -v : v)}`;
const tabOf = (r: Row): Tab => (r.status === "missing" ? "settled" : r.status);
const claimable = (r: Row) => r.status === "settled" && !r.claimed && r.payout !== null && r.payout > 0n;
const day = (ts: number) => new Date(ts * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric" });

const Ticket = () => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" aria-hidden="true">
    <path d="M3 8a2 2 0 002-2h14a2 2 0 002 2v2a2 2 0 000 4v2a2 2 0 00-2 2H5a2 2 0 00-2-2v-2a2 2 0 000-4z" />
    <path d="M14 6v12" strokeDasharray="2 2" />
  </svg>
);

/** Claims one or many positions in as few transactions as fit, behind one wallet prompt. */
function useClaim() {
  const ctx = useCtx();
  const toast = useToast();
  const [busy, setBusy] = useState<string | null>(null); // "all" or a row key
  const run = async (key: string, items: ClaimItem[], total: bigint) => {
    if (busy || !ctx || items.length === 0) return;
    setBusy(key);
    try {
      const sigs = await claimMany(ctx, items);
      bumpChainVersion();
      toast({ title: `Claimed ${formatUsdc(total)}`, link: { href: explorerTxUrl(sigs[sigs.length - 1]), label: "View transaction", external: true } });
    } catch (e) {
      const text = e instanceof Error ? e.message : String(e);
      if (!/rejected the (transaction|request)/i.test(text)) toast({ title: "Claim failed", body: text, tone: "error" });
    } finally {
      setBusy(null);
    }
  };
  return { busy, run };
}

/** The connected wallet's bets: four numbers, then Cal.com-style Live / Upcoming / Ended tabs. */
export function PortfolioView() {
  const { setVisible } = useWalletModal();
  const now = useNow();
  const mine = useMyPositions();
  const combos = useMyComboPositions();
  const balance = useUsdcBalance();
  const { busy, run } = useClaim();
  const [picked, setPicked] = useState<Tab | null>(null);
  const tabList = useRef<HTMLDivElement>(null);

  // names and live returns come from the API (the chain has neither)
  const roundKeys = [...new Set((combos.data ?? []).map(({ position }) => position.round.toBase58()))].sort();
  const sums = usePoll(
    roundKeys.length ? `portfolio-combos:${roundKeys.join(",")}` : null,
    (sig) => Promise.all(roundKeys.map((r) => api.combo(r, sig).catch(() => null))),
    STEP_SECS * 1000,
  );
  const byRound = new Map((sums.data ?? []).flatMap((c) => (c ? [[c.round, c] as const] : [])));

  const head = (
    <>
      <div className={s.label}>Portfolio</div>
      <h1 className={s.h1}>Your bets</h1>
    </>
  );

  if (!mine.owner) {
    return (
      <div className={s.wrap}>
        {head}
        <div className={s.empty}>
          <span className={s.ic}><Ticket /></span>
          <h2>Connect wallet</h2>
          <p>See your live, upcoming and ended bets.</p>
          <Button onClick={() => setVisible(true)}>Connect wallet</Button>
        </div>
      </div>
    );
  }

  const rows: Row[] = [
    ...(combos.data ?? []).map(({ position: p, round: r }): Row => {
      const key = p.round.toBase58();
      const sum = byRound.get(key);
      return {
        key: p.address.toBase58(),
        href: `/combo/${key}`,
        title: sum ? (sum.name ?? "Custom combo") : "Combo",
        traders: r?.members.length ?? null,
        startTs: r?.startTs ?? 0,
        endTs: r?.endTs ?? 0,
        side: p.side,
        amount: p.amount,
        status: r?.status ?? "missing",
        refundOnly: r?.refundOnly ?? false,
        payout: r?.status === "settled" ? positionClaimAmount(r, p) : null,
        worth: r?.status === "live" && sum?.liveReturn != null ? positionClaimAmount({ refundOnly: r.refundOnly, matchedTotal: r.matchedTotal, finalReturn: sum.liveReturn }, p) : null,
        claimed: p.claimed,
        item: { combo: true, round: p.round, side: p.side },
      };
    }),
    ...(mine.data ?? []).map(({ position: p, round: r }): Row => ({
      key: p.address.toBase58(),
      href: null,
      title: "Round",
      traders: null,
      startTs: r?.startTs ?? 0,
      endTs: r?.endTs ?? 0,
      side: p.side,
      amount: p.amount,
      status: r?.status ?? "missing",
      refundOnly: r?.refundOnly ?? false,
      payout: r?.status === "settled" ? positionClaimAmount(r, p) : null,
      worth: null,
      claimed: p.claimed,
      item: { combo: false, round: p.round, side: p.side },
    })),
  ];
  const loading = (combos.loading && !combos.data) || (mine.loading && !mine.data);
  const error = combos.error ?? mine.error;
  const count = (t: Tab) => rows.filter((r) => tabOf(r) === t).length;
  const tab = picked ?? TABS.find((t) => count(t.value) > 0)?.value ?? "live"; // open on the first tab with bets
  const shown = rows.filter((r) => tabOf(r) === tab).sort((a, b) => (tab === "settled" ? b.endTs - a.endTs : a.startTs - b.startTs));

  const toClaim = rows.filter(claimable);
  const claimTotal = toClaim.reduce((a, r) => a + (r.payout ?? 0n), 0n);
  const playing = rows.filter((r) => r.status === "open" || r.status === "live");
  const ended = rows.filter((r) => r.status === "settled" && r.payout !== null);
  const net = ended.reduce((a, r) => a + (r.payout ?? 0n) - r.amount, 0n);
  const left = (ts: number) => (now === null ? "…" : mss(ts - now));
  const val = (v: string) => (loading ? <Bar w={88} h={22} style={{ marginBlock: 3 }} /> : v);

  const onKey = (e: KeyboardEvent) => {
    const i = TABS.findIndex((t) => t.value === tab);
    const next = e.key === "ArrowRight" ? (i + 1) % 3 : e.key === "ArrowLeft" ? (i + 2) % 3 : e.key === "Home" ? 0 : e.key === "End" ? 2 : -1;
    if (next < 0) return;
    e.preventDefault();
    setPicked(TABS[next].value);
    tabList.current?.querySelectorAll<HTMLElement>('[role="tab"]')[next]?.focus();
  };

  if (!loading && !error && rows.length === 0) {
    return (
      <div className={s.wrap}>
        {head}
        <div className={`${s.empty} ${s.dashed} fade`}>
          <span className={s.ic}><Ticket /></span>
          <h2>No bets yet</h2>
          <p>Pick a combo and back or fade it. Rounds last 5 minutes.</p>
          <Button href="/explore">Explore combos</Button>
        </div>
      </div>
    );
  }

  return (
    <div className={s.wrap}>
      {head}
      <div className={s.stats}>
        <div className={s.claimBox} data-on={claimTotal > 0n || undefined}>
          <span>To claim</span>
          <b className="n">{val(amt(claimTotal))}</b>
          {claimTotal > 0n ? (
            <Button className={s.all} busy={busy === "all"} onClick={() => run("all", toClaim.map((r) => r.item), claimTotal)}>Claim all</Button>
          ) : (
            <small>{loading ? "" : "Nothing yet"}</small>
          )}
        </div>
        <div>
          <span>In play</span>
          <b className="n">{val(amt(playing.reduce((a, r) => a + r.amount, 0n)))}</b>
          <small>{loading ? "" : `${playing.length} bet${playing.length === 1 ? "" : "s"}`}</small>
        </div>
        <div>
          <span>Net result</span>
          <b className={`n ${net > 0n ? "up" : net < 0n ? "dn" : ""}`}>{val(signed(net))}</b>
          <small>{loading ? "" : `${ended.length} ended`}</small>
        </div>
        <div>
          <span>Balance</span>
          <b className="n">{balance.data === undefined ? <Bar w={88} h={22} style={{ marginBlock: 3 }} /> : amt(balance.data ?? 0n)}</b>
          <small>test USDC</small>
        </div>
      </div>

      <div ref={tabList} className={s.tabs} role="tablist" aria-label="Bets" onKeyDown={onKey}>
        {TABS.map((t) => (
          <button
            key={t.value}
            type="button"
            role="tab"
            id={`bets-${t.value}`}
            aria-selected={tab === t.value}
            aria-controls="bets-panel"
            tabIndex={tab === t.value ? 0 : -1}
            onClick={() => setPicked(t.value)}
          >
            {t.label}
            {!loading && <span className={`${s.ct} n`}>{count(t.value)}</span>}
          </button>
        ))}
      </div>
      {error && <p className={s.alert} role="alert">{error}</p>}

      <div id="bets-panel" role="tabpanel" aria-labelledby={`bets-${tab}`} className={s.list} aria-busy={loading || undefined}>
        {loading && <SkRows n={3} className={s.skel} />}
        {!loading && shown.length === 0 && <p className={s.none}>{TABS.find((t) => t.value === tab)?.none}</p>}
        {shown.map((r) => {
          const won = r.payout !== null && r.payout >= r.amount;
          return (
            <div key={r.key} className={`${s.row} fade`}>
              <div className={s.when}>
                {r.status === "live" ? (
                  <><b className="n"><i className={s.dot} aria-hidden="true" />{left(r.endTs)}</b><span>left</span></>
                ) : r.status === "open" ? (
                  <><b className="n">{left(r.startTs)}</b><span>to start</span></>
                ) : (
                  <><b className="n">{r.endTs ? hhmm(r.endTs) : "—"}</b><span>{r.endTs ? day(r.endTs) : ""}</span></>
                )}
              </div>
              <div className={s.what}>
                {r.href ? <Link href={r.href}>{r.title}</Link> : <b>{r.title}</b>}
                <span>
                  <span className={`${s.side} ${r.side === "back" ? s.back : s.fade}`}>{r.side === "back" ? "▲ Back" : "▼ Fade"}</span>
                  {r.traders ? `${r.traders} traders` : ""}
                </span>
              </div>
              <div className={s.money}><span>Stake</span><b className="n">{amt(r.amount)}</b></div>
              <div className={s.money}>
                {r.status === "settled" && r.payout !== null ? (
                  <><span>{r.refundOnly ? "Refunded" : won ? "Won" : "Lost"}</span><b className={`n ${r.refundOnly ? "" : won ? "up" : "dn"}`}>{amt(r.payout)}</b></>
                ) : r.status === "missing" ? (
                  <><span>Not found</span><b>—</b></>
                ) : (
                  <><span>Now worth</span><b className={`n ${r.worth === null ? "muted" : r.worth >= r.amount ? "up" : "dn"}`}>{r.worth === null ? "—" : amt(r.worth)}</b></>
                )}
              </div>
              <div className={s.act}>
                {r.status === "open" || r.status === "live" ? (
                  r.href && <Link href={r.href} className={s.view}>View</Link>
                ) : r.claimed ? (
                  <span className="muted">Claimed</span>
                ) : claimable(r) ? (
                  <Button className={s.claim} busy={busy === r.key} onClick={() => run(r.key, [r.item], r.payout ?? 0n)}>Claim</Button>
                ) : (
                  <span className="muted">—</span>
                )}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
