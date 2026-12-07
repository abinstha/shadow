"use client";

import Link from "next/link";
import { useMemo, useState } from "react";
import { api, type UniverseTrader } from "@/lib/api";
import {
  COMBO_DURATIONS,
  COMBO_MAX_MEMBERS,
  COMBO_MIN_MEMBERS,
  MIN_MEMBERS_REASON,
  directionOf,
  startOptions,
} from "@/lib/combo";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { formatTs, formatUsd, formatUsdc, formatWeight, parseUsdcInput, shortKey } from "@/lib/format";
import { openOrJoinCombo, type OpenComboResult } from "@/lib/program";
import type { Side } from "@/lib/shadowMath";
import { explorerAddressUrl } from "@/lib/solana";
import { useCtx, useFeed } from "@/lib/useChain";
import { formatCountdown, useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { ActionButton } from "./ActionButton";
import { ErrorBox, Loading } from "./Status";
import { WalletBanner } from "./WalletBanner";

const arrow = (bps: number) => {
  const d = directionOf(bps);
  return d === "long" ? "▲ long" : d === "short" ? "▼ short" : "flat";
};

/** /combo/new: pick 5..10 universe traders, a length and a start, then open + deposit in one transaction. */
export function ComboBuilder() {
  const ctx = useCtx();
  const now = useNow();
  const feed = useFeed();
  const universe = usePoll("universe", (s) => api.universe(s), STEP_SECS * 1000);
  const [picked, setPicked] = useState<number[]>([]);
  const [duration, setDuration] = useState<number>(COMBO_DURATIONS[0]);
  const [startIdx, setStartIdx] = useState(0);
  const [side, setSide] = useState<Side>("fade");
  const [text, setText] = useState("20");
  const [created, setCreated] = useState<(OpenComboResult & { link: string }) | null>(null);

  // The Feed account is the source of truth for slot -> trader; the API adds stats.
  const { rows, mismatch } = useMemo(() => {
    const chain = feed.data?.universe ?? [];
    const bySlot = new Map<number, UniverseTrader>((universe.data ?? []).map((t) => [t.slot, t]));
    const bad: number[] = [];
    const out = chain.map((pk, slot) => {
      const t = bySlot.get(slot);
      if (t && t.pubkey !== pk.toBase58()) bad.push(slot);
      return { slot, pubkey: pk.toBase58(), stats: t && t.pubkey === pk.toBase58() ? t : null };
    });
    return { rows: out, mismatch: bad };
  }, [feed.data, universe.data]);

  let amount: bigint | null = null;
  let inputError: string | null = null;
  try {
    amount = parseUsdcInput(text);
  } catch (e) {
    inputError = e instanceof Error ? e.message : String(e);
  }

  const starts = now === null ? [] : startOptions(now);
  const count = picked.length;
  const full = count >= COMBO_MAX_MEMBERS;
  const enough = count >= COMBO_MIN_MEMBERS;
  const toggle = (slot: number) =>
    setPicked((p) => (p.includes(slot) ? p.filter((s) => s !== slot) : p.length >= COMBO_MAX_MEMBERS ? p : [...p, slot]));

  const run = async () => {
    if (!ctx) throw new Error("Connect a wallet first.");
    if (amount === null) throw new Error(inputError ?? "Invalid amount.");
    // The start the user sees on screen; openOrJoinCombo checks it against the clock again.
    const startTs = starts[startIdx];
    if (startTs === undefined) throw new Error("Pick a start time.");
    const res = await openOrJoinCombo(ctx, { members: picked, startTs, durationSecs: duration, side, amount });
    setCreated({ ...res, link: `${window.location.origin}/combo/${res.round.toBase58()}` });
    return res.signature;
  };

  return (
    <div className="stack">
      <section>
        <h1>Build your own combo</h1>
        <p className="muted" style={{ maxWidth: "70ch", margin: 0 }}>
          Pick {COMBO_MIN_MEMBERS} to {COMBO_MAX_MEMBERS} traders from the top 20. Your combo follows their equal-weight
          SOL, BTC and ETH positions. Why at least {COMBO_MIN_MEMBERS}: {MIN_MEMBERS_REASON}. The universe holds one
          trader account per owner.
        </p>
      </section>
      <WalletBanner />

      <section className="card">
        <h2>1. Pick traders ({count} of {COMBO_MIN_MEMBERS}–{COMBO_MAX_MEMBERS})</h2>
        <ErrorBox error={feed.error ? `Feed account on devnet: ${feed.error}` : undefined} />
        {feed.data === null && <ErrorBox error="The combo feed does not exist on devnet yet. Nobody can open a combo." />}
        <ErrorBox error={universe.error ? `Trader stats (GET /universe): ${universe.error}` : undefined} />
        {mismatch.length > 0 && (
          <ErrorBox
            error={`GET /universe differs from the on-chain universe at slot ${mismatch.join(", ")}. The list uses the on-chain traders; their stats are hidden.`}
          />
        )}
        {(feed.loading || universe.loading) && <Loading what="traders" />}
        {rows.length > 0 && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Pick</th>
                  <th className="num">#</th>
                  <th>Trader</th>
                  <th className="num">Equity</th>
                  <th className="num" title="Sum of |SOL|, |BTC| and |ETH| weights: how much the trader's positions move the combo">
                    Exposure
                  </th>
                  {ASSETS.map((a) => (
                    <th key={a}>{a}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => {
                  const on = picked.includes(r.slot);
                  return (
                    <tr key={r.slot} className={on ? "selected" : undefined}>
                      <td>
                        <input
                          type="checkbox"
                          aria-label={`Pick trader ${r.pubkey}`}
                          checked={on}
                          disabled={!on && full}
                          onChange={() => toggle(r.slot)}
                        />
                      </td>
                      <td className="num">{r.slot + 1}</td>
                      <td>
                        <Link href={`/trader/${r.pubkey}`} className="mono" title={r.pubkey}>
                          {shortKey(r.pubkey)}
                        </Link>
                      </td>
                      <td className="num">
                        {!r.stats ? "–" : r.stats.equity === null ? <span className="muted small">not active</span> : formatUsd(r.stats.equity)}
                      </td>
                      <td className="num">{r.stats ? formatWeight(r.stats.netExposureBps) : "–"}</td>
                      {[0, 1, 2].map((k) => {
                        const w = r.stats?.weightsBps[k];
                        return (
                          <td key={k} className={w === undefined ? "" : w > 0 ? "up" : w < 0 ? "down" : "muted"}>
                            {w === undefined ? "–" : `${arrow(w)} ${formatWeight(Math.abs(w))}`}
                          </td>
                        );
                      })}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        <p className="small muted" style={{ marginTop: "0.75rem", marginBottom: 0 }}>
          {full
            ? `${COMBO_MAX_MEMBERS} picked: that is the most one combo holds.`
            : enough
              ? "Enough traders picked. You can add more, up to 10."
              : `Pick ${COMBO_MIN_MEMBERS - count} more: ${MIN_MEMBERS_REASON}.`}{" "}
          Traders and their order come from the Feed account on devnet; stats come from the read API.
        </p>
      </section>

      <section className="card stack" style={{ gap: "0.75rem" }}>
        <h2 style={{ margin: 0 }}>2. Length and start</h2>
        <div>
          <div className="stat-label">Length</div>
          <div className="picker" role="group" aria-label="Round length">
            {COMBO_DURATIONS.map((d) => (
              <button key={d} aria-pressed={duration === d} onClick={() => setDuration(d)}>
                {d / 60} min
              </button>
            ))}
          </div>
        </div>
        <div>
          <div className="stat-label">Start (on a 60-second step, at least 60 s from now)</div>
          <div className="picker" role="group" aria-label="Round start">
            {starts.map((s, i) => (
              <button key={i} aria-pressed={startIdx === i} onClick={() => setStartIdx(i)}>
                {formatTs(s)} · in {formatCountdown(s - (now ?? s))}
              </button>
            ))}
          </div>
          <p className="small muted" style={{ margin: "0.35rem 0 0" }}>
            Deposits close at the start. The keeper starts and settles the round; settle replays the shared feed on chain.
          </p>
        </div>
      </section>

      <section className="card stack" style={{ gap: "0.75rem" }}>
        <h2 style={{ margin: 0 }}>3. Your side and stake</h2>
        <div className="segmented" role="group" aria-label="Side">
          <button className="back" aria-pressed={side === "back"} onClick={() => setSide("back")}>
            Back ▲ (wins if it rises)
          </button>
          <button className="fade" aria-pressed={side === "fade"} onClick={() => setSide("fade")}>
            Fade ▼ (wins if it falls)
          </button>
        </div>
        <div>
          <label htmlFor="combo-stake">Stake (test USDC)</label>
          <input
            id="combo-stake"
            type="text"
            inputMode="decimal"
            value={text}
            onChange={(e) => setText(e.target.value)}
            aria-invalid={inputError !== null}
          />
          {inputError && <p className="small down" style={{ margin: "0.25rem 0 0" }}>{inputError}</p>}
        </div>
        <p className="max-loss" style={{ margin: 0 }}>
          Max loss = your stake. Only stake matched by the other side plays; the rest is refunded.
        </p>
        <ActionButton
          className="btn-primary btn-big"
          disabled={!ctx || !enough || amount === null || feed.data == null}
          run={run}
          doneLabel="Combo opened and deposit confirmed"
        >
          Open combo and {side === "back" ? "Back" : "Fade"} {amount === null ? "" : formatUsdc(amount)}
        </ActionButton>
        {!ctx && <p className="small muted" style={{ margin: 0 }}>Connect a wallet to open a combo.</p>}
        {ctx && !enough && (
          <p className="small muted" style={{ margin: 0 }}>
            Pick at least {COMBO_MIN_MEMBERS} traders first: {MIN_MEMBERS_REASON}.
          </p>
        )}
        <p className="small muted" style={{ margin: 0 }}>
          One transaction: open_combo_round, then your deposit. You pay the round account rent (about 0.002 devnet SOL). If
          someone already opened the same traders with the same start, you join that round instead.
        </p>
      </section>

      {created && (
        <section className="card alert-ok" role="status">
          <h2>{created.opened ? "Your combo is open" : "You joined an existing round"}</h2>
          <p style={{ marginBottom: "0.4rem" }}>Share this link so others can Back or Fade it before the start:</p>
          <p className="mono" style={{ overflowWrap: "anywhere" }}>
            <Link href={`/combo/${created.round.toBase58()}`}>{created.link}</Link>
          </p>
          <p className="small muted" style={{ margin: 0 }}>
            Round account:{" "}
            <a href={explorerAddressUrl(created.round.toBase58())} target="_blank" rel="noreferrer" className="mono">
              {created.round.toBase58()}
            </a>
          </p>
        </section>
      )}
    </div>
  );
}
