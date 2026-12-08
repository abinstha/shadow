"use client";

import { useEffect, useRef, useState } from "react";
import { useWalletModal } from "@solana/wallet-adapter-react-ui";
import { PublicKey } from "@solana/web3.js";
import type { ComboSummary, UniverseTrader } from "@/lib/api";
import { avgWeights, mss, traderKeys } from "@/lib/comboView";
import { ASSETS } from "@/lib/config";
import { formatUsdc } from "@/lib/format";
import { depositCombo } from "@/lib/program";
import { bumpChainVersion } from "@/lib/refresh";
import { payout, type Side } from "@/lib/shadowMath";
import { explorerTxUrl } from "@/lib/solana";
import { useCtx } from "@/lib/useChain";
import { Avatars } from "./ui/Avatars";
import { Button } from "./ui/Button";
import { Segmented } from "./ui/Segmented";
import { CheckIcon, ClockIcon, CloseIcon } from "./ui/icons";
import s from "./BetOverlay.module.css";

/** The round being bet on: an API summary, or the on-chain round with its address as `round`. */
export type BetTarget = Pick<ComboSummary, "round" | "name" | "members" | "startTs" | "endTs" | "backTotal" | "fadeTotal">;

const STAKES = [10, 25, 50, 100];
const MOVES = [-2, -1, 0, 1, 2];

const usdc = (n: number) => BigInt(n) * 1_000_000n;
const word = (side: Side) => (side === "back" ? "Back" : "Fade");

/**
 * Quick-bet modal over Explore: combo context on the left, "Your call" on the right.
 * Mount it to open; Escape, the ✕ or a backdrop click call `onClose` (unmount it then).
 * `universe` only when it is the round's epoch (else holdings show "…").
 */
export function BetOverlay({ target, now, universe, onClose }: {
  target: BetTarget; now: number | null; universe: UniverseTrader[] | undefined; onClose: () => void;
}) {
  const ctx = useCtx();
  const { visible: walletOpen, setVisible } = useWalletModal();
  const [side, setSide] = useState<Side>("back");
  const [stake, setStake] = useState(25);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sig, setSig] = useState<string | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  // the wallet picker lives outside this modal (which makes the rest of the page inert),
  // so step aside while it is open and come back with every choice intact
  const handoff = useRef(false);

  useEffect(() => {
    const d = dialog.current;
    if (d && !d.open) d.showModal();
    heading.current?.focus();
  }, []);

  useEffect(() => {
    if (walletOpen || !handoff.current) return;
    handoff.current = false;
    dialog.current?.removeAttribute("data-closing");
    dialog.current?.showModal();
    heading.current?.focus();
  }, [walletOpen]);

  // land on the new state, not on a button that just vanished
  useEffect(() => {
    heading.current?.focus();
  }, [done]);

  // fade out, then close; reduced motion closes at once
  const close = () => {
    const d = dialog.current;
    if (busy || !d || d.hasAttribute("data-closing")) return;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return d.close();
    d.setAttribute("data-closing", "");
    d.addEventListener("animationend", (e) => e.target === d && d.close());
  };

  const open = now !== null && now < target.startTs;
  const n = target.members.length;
  const mins = Math.round((target.endTs - target.startTs) / 60);
  const w = avgWeights(target.members, universe);
  const amount = usdc(stake);
  const label = busy ? "Confirming…" : !open ? "Bets closed" : ctx ? `Confirm · ${word(side)} ${stake} USDC` : "Connect wallet";

  const confirm = async () => {
    if (busy || !open) return;
    if (!ctx) {
      handoff.current = true;
      dialog.current?.close();
      return setVisible(true);
    }
    setError(null);
    setBusy(true);
    try {
      setSig(await depositCombo(ctx, { round: new PublicKey(target.round), side, amount }));
      bumpChainVersion();
      setDone(true);
    } catch (e) {
      const text = e instanceof Error ? e.message : String(e);
      if (!/rejected the transaction/i.test(text)) setError(text);
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog
      ref={dialog}
      className={s.dialog}
      aria-labelledby="bet-name"
      aria-modal="true"
      onClose={() => !handoff.current && onClose()}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
      onClick={(e) => e.target === e.currentTarget && close()}
    >
      <div className={s.bet}>
        <div className={s.left}>
          <Avatars keys={traderKeys(target.members, universe)} max={6} label={`${n} traders`} />
          <div className={s.name} id="bet-name">{target.name ?? "Custom combo"}</div>
          <h3>Will this group make money in {mins} minutes?</h3>
          <span className={s.clock}>
            <ClockIcon />
            {now === null ? "…" : open ? <>Closes in <b className="n">{mss(target.startTs - now)}</b></> : "Closed"}
          </span>
          <ul className={s.hold} aria-label="Holdings">
            {ASSETS.map((a, i) => {
              const v = w[i] / 10_000;
              return (
                <li key={a}>
                  <span>{a}</span>
                  <b className={v > 0 ? "up" : v < 0 ? "dn" : "muted"}>
                    {universe ? `${v > 0 ? "Long" : v < 0 ? "Short" : "Flat"} ${Math.abs(v).toFixed(2)}×` : "…"}
                  </b>
                </li>
              );
            })}
          </ul>
        </div>

        <div className={s.right}>
          {!done ? (
            <div className={s.call}>
              <div className={s.row}>
                <h4 ref={heading} tabIndex={-1}>Your call</h4>
                <Segmented
                  label="Side"
                  value={side}
                  onChange={setSide}
                  locked={busy}
                  options={[{ value: "back", label: "Back" }, { value: "fade", label: "Fade" }]}
                />
              </div>
              {STAKES.map((v) => (
                <button key={v} type="button" className={s.slot} aria-pressed={stake === v} disabled={busy} onClick={() => setStake(v)}>
                  {v} USDC <small>· up to {2 * v}</small>
                </button>
              ))}
              <div className={s.rows} aria-label="Payout by group move">
                {MOVES.map((p) => {
                  const text = formatUsdc(payout(amount, side, BigInt(p) * 10_000_000n));
                  return (
                    <div key={p} data-now={p === 0 || undefined}>
                      <span>{p > 0 ? "+" : p < 0 ? "−" : ""}{Math.abs(p)}%</span>
                      <b key={text} className={s.num}>{text}</b>
                    </div>
                  );
                })}
              </div>
              <Button block busy={busy} onClick={confirm} disabled={!open} className={s.confirm}>
                <span key={label} className="beat">{label}</span>
              </Button>
              {error && <p role="alert" className={s.error}>{error}</p>}
              <div className={s.pool}>
                <span>Back {formatUsdc(target.backTotal)}</span>
                <span>Fade {formatUsdc(target.fadeTotal)}</span>
              </div>
              <p className={s.legal}>Lose at most your stake. Unmatched stake is refunded.</p>
            </div>
          ) : (
            <div className={`${s.call} ${s.land}`}>
              <span className={s.tick}><CheckIcon /></span>
              <h4 ref={heading} tabIndex={-1}>Bet placed</h4>
              <p className={s.legal}>
                {word(side)} · {stake} USDC
                {now !== null && open && <> · starts in <b className="n">{mss(target.startTs - now)}</b></>}
              </p>
              <Button block href={`/combo/${target.round}`} className={s.confirm}>Watch the round</Button>
              <Button block variant="light" onClick={close} className={s.confirm}>Done</Button>
              {sig && (
                <a className={s.ext} href={explorerTxUrl(sig)} target="_blank" rel="noreferrer">View transaction ↗</a>
              )}
            </div>
          )}
        </div>

        <button type="button" className={s.x} onClick={close} aria-label="Close" disabled={busy}>
          <CloseIcon />
        </button>
      </div>
    </dialog>
  );
}
