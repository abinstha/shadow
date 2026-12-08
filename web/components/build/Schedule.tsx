"use client";

import { useState, type KeyboardEvent } from "react";
import { useWalletModal } from "@solana/wallet-adapter-react-ui";
import type { ComboSummary, Weights } from "@/lib/api";
import { COMBO_DURATIONS, COMBO_MAX_LEAD_SECS, COMBO_MIN_MEMBERS, START_MARGIN_SECS, STEP_SECS } from "@/lib/combo";
import { hhmm, stanceText } from "@/lib/comboView";
import { formatFixed } from "@/lib/format";
import { openOrJoinCombo } from "@/lib/program";
import { bumpChainVersion } from "@/lib/refresh";
import { payout, type Side } from "@/lib/shadowMath";
import { useCtx } from "@/lib/useChain";
import { Avatars } from "../ui/Avatars";
import { Button } from "../ui/Button";
import { ClockIcon } from "../ui/icons";
import { Segmented } from "../ui/Segmented";
import { useToast } from "../ui/Toast";
import { Created } from "./Created";
import c from "../combo/Combo.module.css"; // "Your call" pane: same look as the combo page
import s from "./Build.module.css";

const STAKES = [10, 25, 50, 100];
const TILES = 60; // one per minute for the next hour
const ROW = 5; // timetable: one row per 5 minutes
const OUTCOMES: [string, number][] = [["If the group gains 1%", 1], ["If it stays flat", 0], ["If it loses 1%", -1]];
type Phase = "idle" | "sending" | "done";

const sameMembers = (a: number[], b: number[]) => a.length === b.length && [...a].sort((x, y) => x - y).every((v, i) => v === [...b].sort((x, y) => x - y)[i]);

/** Step 2: the combo, a start minute in the next hour, then "Your call": side, stake, one transaction. */
export function Schedule({ picked, keys, w, now, open, feedReady }: {
  picked: number[]; keys: string[]; w: Weights; now: number | null; open: ComboSummary[] | undefined; feedReady: boolean;
}) {
  const ctx = useCtx();
  const { setVisible } = useWalletModal();
  const toast = useToast();
  const [duration, setDuration] = useState<number>(COMBO_DURATIONS[0]);
  const [chosen, setChosen] = useState<number | null>(null);
  const [side, setSide] = useState<Side>("back");
  const [stake, setStake] = useState(25);
  const [phase, setPhase] = useState<Phase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<{ round: string; opened: boolean } | null>(null);

  const base = now === null ? 0 : Math.floor(now / STEP_SECS) * STEP_SECS;
  const minStart = now === null ? 0 : Math.ceil((now + START_MARGIN_SECS) / STEP_SECS) * STEP_SECS;
  const maxStart = now === null ? 0 : now + COMBO_MAX_LEAD_SECS;
  const allowed = (t: number) => t >= minStart && t <= maxStart;
  // keep the pick while it's still valid; otherwise default to 3 minutes out (time to share the link)
  const start = chosen !== null && allowed(chosen) ? chosen : minStart + 2 * STEP_SECS;
  const tiles = Array.from({ length: TILES }, (_, i) => base + i * STEP_SECS);
  const joinable = (t: number) => open?.find((c) => c.startTs === t && sameMembers(c.members, picked));
  const existing = picked.length ? joinable(start) : undefined;

  const busy = phase !== "idle";
  const enough = picked.length >= COMBO_MIN_MEMBERS;
  const word = side === "back" ? "Back" : "Fade";
  const reset = <T,>(set: (v: T) => void) => (v: T) => {
    if (busy) return;
    setError(null);
    set(v);
  };

  const pickTile = (t: number) => !busy && allowed(t) && (setError(null), setChosen(t));
  const onTileKey = (e: KeyboardEvent<HTMLDivElement>) => {
    // left/right: one minute; up/down: one timetable row (5 minutes)
    const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: ROW, ArrowUp: -ROW }[e.key];
    if (!step) return;
    e.preventDefault();
    let i = tiles.indexOf(start) + step;
    while (i >= 0 && i < TILES && !allowed(tiles[i])) i += Math.sign(step);
    if (i >= 0 && i < TILES) {
      pickTile(tiles[i]);
      e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]')[i]?.focus();
    }
  };

  const place = async () => {
    if (busy || !enough || !feedReady) return;
    if (!ctx) return setVisible(true);
    setError(null);
    setPhase("sending");
    try {
      const res = await openOrJoinCombo(ctx, { members: picked, startTs: start, durationSecs: duration, side, amount: BigInt(stake) * 1_000_000n });
      bumpChainVersion();
      setPhase("done");
      setCreated({ round: res.round.toBase58(), opened: res.opened });
      toast({
        title: res.opened ? "Combo opened" : "Joined",
        body: `${word} · ${stake} USDC · starts ${hhmm(start)}`,
        link: { href: `/combo/${res.round.toBase58()}`, label: "View round" },
      });
      setTimeout(() => setPhase("idle"), 1600);
    } catch (e) {
      setPhase("idle");
      const text = e instanceof Error ? e.message : String(e);
      if (!/rejected the transaction/i.test(text)) setError(text);
    }
  };

  const label =
    phase === "sending" ? "Confirming…"
    : phase === "done" ? (created?.opened ? "Combo opened ✓" : "Joined ✓")
    : !enough ? `Pick ${COMBO_MIN_MEMBERS - picked.length} more trader${COMBO_MIN_MEMBERS - picked.length === 1 ? "" : "s"}`
    : !ctx ? "Connect wallet"
    : `${existing ? "Join" : "Open"} and ${word} ${stake} USDC`;

  return (
    <>
      <div className={s.sched}>
        <div className={s.info}>
          <Avatars keys={keys} max={6} />
          <div className={s.kind}>Combo</div>
          <h2>{picked.length} traders</h2>
          <p>{stanceText(w)}</p>
          <div className={s.meta}>
            <div><ClockIcon /><Segmented label="Round length" value={duration} onChange={reset(setDuration)} locked={busy} options={COMBO_DURATIONS.map((d) => ({ value: d, label: `${d / 60}m` }))} /></div>
            <div><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true"><path d="M4 17l6-6 4 4 6-8" /></svg>Pays 5× the move, up to 2× your stake</div>
          </div>
        </div>

        <div>
          <div className={s.calHead}><b>Start time</b>{now !== null && <span>{hhmm(base)} – {hhmm(base + (TILES - 1) * STEP_SECS)}</span>}</div>
          <div className={s.tiles} role="radiogroup" aria-label="Start time" onKeyDown={onTileKey}>
            {Array.from({ length: TILES / ROW }, (_, r) => tiles.slice(r * ROW, r * ROW + ROW)).map((row) => (
              <div key={row[0]} className={s.ttRow}>
                <span aria-hidden="true">{now === null ? "" : hhmm(row[0])}</span>
                {row.map((t) => {
                  const ok = now !== null && allowed(t);
                  const sel = ok && t === start;
                  const join = ok && picked.length > 0 && joinable(t);
                  return (
                    <button
                      key={t}
                      type="button"
                      role="radio"
                      aria-checked={sel}
                      tabIndex={sel ? 0 : -1}
                      disabled={!ok}
                      data-join={join ? true : undefined}
                      onClick={() => pickTile(t)}
                      aria-label={`Start at ${hhmm(t)}${join ? ", same combo already open: you join it" : ""}`}
                    >
                      {now === null ? "" : `:${hhmm(t).slice(3)}`}
                    </button>
                  );
                })}
              </div>
            ))}
          </div>
          <div className={s.legend}><span><i />Same combo already open: you join it</span></div>
        </div>

        <div className={c.call}>
          <div className={c.top}>
            <b>Your call</b>
            <Segmented<Side> label="Your side" value={side} onChange={reset(setSide)} locked={busy} options={[{ value: "back", label: "Back" }, { value: "fade", label: "Fade" }]} />
          </div>
          <span className={c.cap} id="sched-stake">Stake</span>
          <div className={c.stakes} role="group" aria-labelledby="sched-stake">
            {STAKES.map((n) => (
              <button key={n} type="button" className={c.slot} aria-pressed={n === stake} disabled={busy} onClick={() => reset(setStake)(n)}>
                <b>{n}</b><small>USDC</small>
              </button>
            ))}
          </div>
          <span className={c.cap}>You get</span>
          <div className={c.rows} aria-label="Payout by group move">
            {OUTCOMES.map(([what, m]) => (
              <div key={m}><span>{what}</span><b className="n">{formatFixed(payout(BigInt(stake) * 1_000_000n, side, BigInt(m) * 10_000_000n), 6, 2)}</b></div>
            ))}
          </div>
          <Button block className={c.confirm} busy={phase === "sending"} onClick={place} disabled={!enough || !feedReady}>
            <span key={label} className="beat">{label}</span>
          </Button>
          {error && <p role="alert" className={s.error}>{error}</p>}
          <p className={c.legal}>
            {now === null ? "" : `Starts ${hhmm(start)}, in ${Math.max(1, Math.round((start - now) / 60))} min. `}
            {existing ? "Joins the round already open then." : "One transaction, about 0.002 SOL."}
          </p>
        </div>
      </div>

      {created && <Created round={created.round} opened={created.opened} />}
    </>
  );
}
