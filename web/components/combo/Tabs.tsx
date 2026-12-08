"use client";

import Link from "next/link";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { UniverseTrader } from "@/lib/api";
import { formatUsd, formatUsdc, shortKey } from "@/lib/format";
import { positionClaimAmount, roundMatchedTotal, type ChainComboRound, type ChainPosition } from "@/lib/program";
import { matchedAmount } from "@/lib/shadowMath";
import { explorerAddressUrl } from "@/lib/solana";
import { keyGradient } from "../ui/Avatars";
import s from "./Combo.module.css";

const TABS = ["Traders", "Your bets", "Round"] as const;

const Weight = ({ bps }: { bps: number | undefined }) =>
  bps === undefined || Math.abs(bps) < 500 ? (
    <span className="muted">–</span>
  ) : (
    <span className={bps > 0 ? "up" : "dn"}>{bps > 0 ? "+" : "−"}{(Math.abs(bps) / 10_000).toFixed(2)}×</span>
  );

/** Traders, your bets and round facts under the chart (terminal layout). `traderKeys[i]` is the pubkey of member i, only when the epoch matches. */
export function Tabs({ round, traderKeys, universe, mine, owner }: {
  round: ChainComboRound; traderKeys: (string | undefined)[]; universe: UniverseTrader[] | undefined; mine: ChainPosition[]; owner: boolean;
}) {
  const [tab, setTab] = useState<(typeof TABS)[number]>("Traders");
  const [copied, setCopied] = useState(false);
  const addr = round.address.toBase58();
  const byKey = new Map((universe ?? []).map((t) => [t.pubkey, t]));
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);
  const copy = () => {
    void navigator.clipboard.writeText(`${location.origin}/combo/${addr}`).then(() => setCopied(true));
  };
  const onKey = (e: KeyboardEvent) => {
    const i = TABS.indexOf(tab);
    const next = e.key === "ArrowRight" ? (i + 1) % TABS.length : e.key === "ArrowLeft" ? (i + TABS.length - 1) % TABS.length : e.key === "Home" ? 0 : e.key === "End" ? TABS.length - 1 : -1;
    if (next < 0) return;
    e.preventDefault();
    setTab(TABS[next]);
    list.current?.querySelectorAll<HTMLElement>('[role="tab"]')[next]?.focus();
  };

  return (
    <div className={`${s.onlyTerm} ${s.strip}`}>
      <div ref={list} className={s.tabs} role="tablist" aria-label="Details" onKeyDown={onKey}>
        {TABS.map((t) => (
          <button key={t} type="button" role="tab" id={`tab-${t}`} aria-selected={t === tab} aria-controls="tabpanel" tabIndex={t === tab ? 0 : -1} onClick={() => setTab(t)}>{t}</button>
        ))}
      </div>
      <div role="tabpanel" id="tabpanel" aria-labelledby={`tab-${tab}`}>
      {tab === "Traders" && (
        <div className={s.scroll}>
          <table className={s.tbl}>
            <thead>
              <tr><th>Trader</th><th className={s.r}>Equity</th><th className={s.r}>SOL</th><th className={s.r}>BTC</th><th className={s.r}>ETH</th></tr>
            </thead>
            <tbody>
              {round.members.map((slot, i) => {
                const pk = traderKeys[i];
                const t = pk ? byKey.get(pk) : undefined;
                const idle = !t || t.equity === null;
                return (
                  <tr key={slot} className={idle ? s.off : undefined}>
                    <td>
                      <span className={s.who}>
                        <span className={s.av} style={{ background: keyGradient(pk ?? `slot-${slot}`) }} />
                        {pk ? <Link href={`/trader/${pk}`} className="addr" title={pk}>{shortKey(pk)}</Link> : <span className="addr">Slot {slot}</span>}
                      </span>
                    </td>
                    <td className={s.r}>{!t ? "–" : t.equity === null ? "Idle" : formatUsd(t.equity)}</td>
                    {[0, 1, 2].map((k) => (
                      <td key={k} className={s.r}><Weight bps={t?.weightsBps[k]} /></td>
                    ))}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {tab === "Your bets" &&
        (mine.length === 0 ? (
          <p className={s.empty}>{owner ? "No bets yet." : "Connect wallet to see your bets."}</p>
        ) : (
          <div className={s.scroll}>
            <table className={s.tbl}>
              <thead>
                <tr><th>Side</th><th className={s.r}>Stake</th><th className={s.r}>Matched</th><th className={s.r}>Payout</th></tr>
              </thead>
              <tbody>
                {mine.map((p) => (
                  <tr key={p.address.toBase58()}>
                    <td>{p.side === "back" ? "Back" : "Fade"}</td>
                    <td className={s.r}>{formatUsdc(p.amount)}</td>
                    <td className={s.r}>{round.refundOnly ? "0" : formatUsdc(matchedAmount(p.offset, p.amount, roundMatchedTotal(round)))}</td>
                    <td className={s.r}>{round.status === "settled" ? formatUsdc(positionClaimAmount(round, p)) : "–"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ))}
      {tab === "Round" && (
        <div className={s.facts}>
          <div><span>Address</span><a href={explorerAddressUrl(addr)} target="_blank" rel="noreferrer" className="addr">{shortKey(addr)} ↗</a></div>
          <div><span>Opener</span><a href={explorerAddressUrl(round.opener.toBase58())} target="_blank" rel="noreferrer" className="addr">{shortKey(round.opener.toBase58())} ↗</a></div>
          <div><span>Share</span><button type="button" onClick={copy}>{copied ? "Copied" : "Copy"}</button></div>
          <div><span>Back</span><b>{formatUsdc(round.backTotal)}</b></div>
          <div><span>Fade</span><b>{formatUsdc(round.fadeTotal)}</b></div>
          <div><span>Matched</span><b>{formatUsdc(round.status === "open" ? roundMatchedTotal(round) : round.matchedTotal)}</b></div>
          <div><span>Paid out</span><b>{formatUsdc(round.paidOut)}</b></div>
        </div>
      )}
      </div>
    </div>
  );
}
