"use client";

import { useState } from "react";
import type { Round } from "@/lib/api";
import { indexChainIds } from "@/lib/config";
import { formatTs, formatUsdc, parseUsdcInput } from "@/lib/format";
import { deposit } from "@/lib/program";
import { liveRoundEndingFirst, nextOpenRound, startingRounds } from "@/lib/rounds";
import { previewMatch, type Side } from "@/lib/shadowMath";
import { explorerAddressUrl, onChainIndexId } from "@/lib/solana";
import { useCtx, useRoundOnChain } from "@/lib/useChain";
import { formatCountdown, useNow } from "@/lib/useNow";
import { ActionButton } from "./ActionButton";
import { ErrorBox } from "./Status";

function minutes(r: Round): string {
  const m = Math.round((r.endTs - r.startTs) / 60);
  return m >= 60 && m % 60 === 0 ? `${m / 60} h` : `${m} min`;
}

/** Countdowns to the next round start and the live round end, then Back / Fade. */
export function BetPanel({ indexId, rounds }: { indexId: string; rounds: Round[] | undefined }) {
  const now = useNow();
  const ctx = useCtx();
  const [text, setText] = useState("10");

  let chainId: bigint | null = null;
  let chainIdError: string | null = null;
  try {
    chainId = onChainIndexId(indexId, indexChainIds());
  } catch (e) {
    chainIdError = e instanceof Error ? e.message : String(e);
  }

  const next = rounds && now !== null ? nextOpenRound(rounds, now) : null;
  const live = rounds ? liveRoundEndingFirst(rounds) : null;
  const starting = rounds && now !== null ? startingRounds(rounds, now) : [];
  const chain = useRoundOnChain(chainId, next?.startTs ?? null);
  const onChain = chain.data?.round ?? null;
  const book = chain.data?.book ?? null;

  let amount: bigint | null = null;
  let inputError: string | null = null;
  try {
    amount = parseUsdcInput(text);
  } catch (e) {
    inputError = e instanceof Error ? e.message : String(e);
  }

  const canBet = ctx !== null && amount !== null && next !== null && onChain !== null && onChain.status === "open";
  const bet = (side: Side) => async () => {
    if (!ctx) throw new Error("Connect a wallet first.");
    if (amount === null) throw new Error(inputError ?? "Invalid amount.");
    if (chainId === null || !next) throw new Error(chainIdError ?? "No open round.");
    return deposit(ctx, { indexId: chainId, startTs: next.startTs, side, amount });
  };
  const preview = (side: Side) =>
    onChain && amount !== null ? previewMatch(side, amount, onChain.backTotal, onChain.fadeTotal) : null;

  return (
    <div className="stack" style={{ gap: "0.75rem" }}>
      <div className="countdowns">
        <div className="countdown">
          <div className="stat-label">Next round starts in</div>
          <div className="stat-value">
            {now === null || !rounds ? "…" : next ? formatCountdown(next.startTs - now) : "no open round"}
          </div>
          {next && <div className="small muted">{formatTs(next.startTs)} · runs {minutes(next)}</div>}
        </div>
        <div className="countdown">
          <div className="stat-label">Live round ends in</div>
          <div className="stat-value">
            {now === null || !rounds
              ? "…"
              : live
                ? live.endTs > now
                  ? formatCountdown(live.endTs - now)
                  : "settling…"
                : "no live round"}
          </div>
          {live && <div className="small muted">ends {formatTs(live.endTs)}</div>}
        </div>
      </div>
      {starting.length > 0 && (
        <p className="small muted" style={{ margin: 0 }}>
          {starting.length} round{starting.length > 1 ? "s" : ""} passed the start time and wait{starting.length > 1 ? "" : "s"} for
          the keeper to start {starting.length > 1 ? "them" : "it"}.
        </p>
      )}

      <ErrorBox error={chainIdError ?? undefined} />
      <ErrorBox error={chain.error} />
      {next && chain.data && onChain === null && (
        <ErrorBox
          error={`Round ${next.roundId} is in the API but not on devnet (expected account ${chain.data.address.toBase58()}). Deposits are off until the keeper opens it on chain.`}
        />
      )}

      <div>
        <label htmlFor="bet-amount">Stake (test USDC)</label>
        <input
          id="bet-amount"
          type="text"
          inputMode="decimal"
          value={text}
          onChange={(e) => setText(e.target.value)}
          aria-invalid={inputError !== null}
        />
        {inputError && <p className="small down" style={{ margin: "0.25rem 0 0" }}>{inputError}</p>}
      </div>
      <p className="max-loss" style={{ margin: 0 }}>
        Max loss = your stake. Best case = 2× your matched stake.
      </p>
      <div className="bet-buttons">
        <ActionButton className="back" disabled={!canBet} run={bet("back")} doneLabel="Back deposit confirmed">
          Back ▲
        </ActionButton>
        <ActionButton className="fade" disabled={!canBet} run={bet("fade")} doneLabel="Fade deposit confirmed">
          Fade ▼
        </ActionButton>
      </div>
      {!ctx && <p className="small muted" style={{ margin: 0 }}>Connect a wallet to bet.</p>}

      {onChain && (
        <div className="book">
          <div>
            <div className="stat-label">Back</div>
            <strong>{book ? book.backCount : "…"}</strong> wallet{book?.backCount === 1 ? "" : "s"} ·{" "}
            {formatUsdc(onChain.backTotal)}
            {book?.houseBack && (
              <div className="small muted">
                house deposited {formatUsdc(book.houseBack.deposited)}, matched {formatUsdc(book.houseBack.matched)}
              </div>
            )}
            {preview("back") && (
              <div className="small muted">
                your {formatUsdc(amount ?? 0n)} on Back would match {formatUsdc(preview("back")!.matched)}
              </div>
            )}
          </div>
          <div>
            <div className="stat-label">Fade</div>
            <strong>{book ? book.fadeCount : "…"}</strong> wallet{book?.fadeCount === 1 ? "" : "s"} ·{" "}
            {formatUsdc(onChain.fadeTotal)}
            {book?.houseFade && (
              <div className="small muted">
                house deposited {formatUsdc(book.houseFade.deposited)}, matched {formatUsdc(book.houseFade.matched)}
              </div>
            )}
            {preview("fade") && (
              <div className="small muted">
                your {formatUsdc(amount ?? 0n)} on Fade would match {formatUsdc(preview("fade")!.matched)}
              </div>
            )}
          </div>
        </div>
      )}
      {book && book.houseBack === null && (
        <p className="small muted" style={{ margin: 0 }}>House wallet not configured (NEXT_PUBLIC_HOUSE_WALLET).</p>
      )}
      {onChain && chain.data && (
        <p className="small muted" style={{ margin: 0 }}>
          Totals read from the round account on devnet:{" "}
          <a href={explorerAddressUrl(chain.data.address.toBase58())} target="_blank" rel="noreferrer" className="mono">
            {chain.data.address.toBase58().slice(0, 6)}…
          </a>
          . &quot;Matched&quot; assumes the round started now. Unmatched stake is refunded in full.
        </p>
      )}
    </div>
  );
}
