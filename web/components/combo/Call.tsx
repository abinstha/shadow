"use client";

import { useState } from "react";
import { useWalletModal } from "@solana/wallet-adapter-react-ui";
import type { ComboSummary } from "@/lib/api";
import { mss } from "@/lib/comboView";
import { formatFixed, formatReturn, formatUsdc } from "@/lib/format";
import { claimCombo, depositCombo, positionClaimAmount, roundMatchedTotal, type ChainComboRound, type ChainPosition } from "@/lib/program";
import { bumpChainVersion } from "@/lib/refresh";
import { payout, type Side } from "@/lib/shadowMath";
import { explorerTxUrl } from "@/lib/solana";
import { useCtx } from "@/lib/useChain";
import { Button } from "../ui/Button";
import { Segmented } from "../ui/Segmented";
import { useToast } from "../ui/Toast";
import s from "./Combo.module.css";

const STAKES = [10, 25, 50, 100];
const OUTCOMES: [string, number][] = [["If the group gains 1%", 1], ["If it stays flat", 0], ["If it loses 1%", -1]];
const word = (side: Side) => (side === "back" ? "Back" : "Fade");
const rejected = (e: unknown) => /rejected the transaction/i.test(e instanceof Error ? e.message : String(e));
const money = (v: bigint) => formatFixed(v, 6, 2);

/** Right column: place a call while open, watch it while live, claim once settled. */
export function Call({ round, summary, mine, now }: { round: ChainComboRound; summary?: ComboSummary; mine: ChainPosition[]; now: number | null }) {
  const ctx = useCtx();
  const { setVisible } = useWalletModal();
  const toast = useToast();
  const [side, setSide] = useState<Side>("back");
  const [stake, setStake] = useState(25);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canDeposit = round.status === "open" && now !== null && now < round.startTs;
  const amount = BigInt(stake) * 1_000_000n;
  const label = canDeposit ? `Confirm · ${word(side)} ${stake} USDC` : "Bets closed";

  const run = async (id: string, act: () => Promise<string>, done: string) => {
    if (busy) return;
    setError(null);
    setBusy(id);
    try {
      const sig = await act();
      bumpChainVersion();
      toast({ title: done, tone: "ok", link: { href: explorerTxUrl(sig), label: "View transaction", external: true } });
    } catch (e) {
      if (!rejected(e)) setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const confirm = () => {
    if (!canDeposit) return;
    if (!ctx) return setVisible(true);
    void run("deposit", () => depositCombo(ctx, { round: round.address, side, amount }), `${word(side)} ${stake} USDC placed`);
  };

  const bets = mine.length > 0 && (
    <div className={s.rows}>
      {mine.map((p) => (
        <div key={p.address.toBase58()}>
          <span>{word(p.side)} {formatUsdc(p.amount)}</span>
          {round.status === "settled" ? (
            p.claimed ? (
              <span>Claimed</span>
            ) : (
              <Button
                variant="dark"
                className={s.claim}
                busy={busy === p.address.toBase58()}
                onClick={() => ctx && void run(p.address.toBase58(), () => claimCombo(ctx, { round: p.round, side: p.side }), "Claimed")}
              >
                Claim {formatUsdc(positionClaimAmount(round, p))}
              </Button>
            )
          ) : (
            <span>{round.status === "live" ? "Live" : "Upcoming"}</span>
          )}
        </div>
      ))}
    </div>
  );

  if (round.status === "open") {
    return (
      <div className={`${s.call} ${s.land}`} key={round.status}>
        <div className={s.top}>
          <b>Your call</b>
          <Segmented label="Side" value={side} onChange={setSide} locked={busy !== null} options={[{ value: "back", label: "Back" }, { value: "fade", label: "Fade" }]} />
        </div>
        <span className={s.cap} id="stake-cap">Stake</span>
        <div className={s.stakes} role="group" aria-labelledby="stake-cap">
          {STAKES.map((n) => (
            <button key={n} type="button" className={s.slot} aria-pressed={n === stake} disabled={busy !== null} onClick={() => setStake(n)}>
              <b>{n}</b><small>USDC</small>
            </button>
          ))}
        </div>
        <span className={s.cap}>You get</span>
        <div className={s.rows} aria-label="Payout by group move">
          {OUTCOMES.map(([what, m]) => {
            const text = money(payout(amount, side, BigInt(m) * 10_000_000n));
            return (
              <div key={m}>
                <span>{what}</span>
                <b key={text} className={s.num}>{text}</b>
              </div>
            );
          })}
        </div>
        <Button className={s.confirm} busy={busy === "deposit"} disabled={!canDeposit} onClick={confirm}>
          <span key={label} className="beat">{label}</span>
        </Button>
        {error && <p className={s.err} role="alert">{error}</p>}
        {bets}
        <p className={s.legal}>
          Capped at {stake * 2} USDC. {word(side)} pool {formatUsdc(side === "back" ? round.backTotal : round.fadeTotal)} so far. Lose at most your stake; unmatched stake is refunded.
        </p>
      </div>
    );
  }

  const live = round.status === "live";
  const ret = live ? (summary?.liveReturn ?? null) : round.refundOnly ? null : round.finalReturn;
  return (
    <div className={`${s.call} ${s.land}`} key={round.status}>
      <div className={s.top}>
        <b>{live ? "Live" : "Result"}</b>
      </div>
      <div className={s.rows}>
        <div>
          <span>{live ? "Value" : "Return"}</span>
          <b className={ret === null ? undefined : ret > 0n ? "up" : ret < 0n ? "dn" : undefined}>{ret === null ? "–" : formatReturn(ret)}</b>
        </div>
        <div>
          <span>{live ? "Time left" : "Matched"}</span>
          <b>{live ? (now === null ? "…" : mss(round.endTs - now)) : formatUsdc(round.matchedTotal)}</b>
        </div>
        {!live && (
          <div>
            <span>Your payout</span>
            <b>{mine.length ? formatUsdc(mine.reduce((t, p) => t + positionClaimAmount(round, p), 0n)) : "–"}</b>
          </div>
        )}
        {live && (
          <div>
            <span>Matched</span>
            <b>{formatUsdc(roundMatchedTotal(round))}</b>
          </div>
        )}
      </div>
      {mine.length === 0 && <p className={s.legal}>{ctx ? "You didn't bet in this round." : "Connect a wallet to see your bets."}</p>}
      {bets}
      {error && <p className={s.err} role="alert">{error}</p>}
      {round.refundOnly && <p className={s.legal}>Refund only. Every stake is returned.</p>}
    </div>
  );
}
