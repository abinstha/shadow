"use client";

import { useState } from "react";
import { formatUsdc, parseUsdcInput } from "@/lib/format";
import { depositCombo } from "@/lib/program";
import { previewMatch, type Side } from "@/lib/shadowMath";
import { explorerAddressUrl } from "@/lib/solana";
import type { ComboOnChain } from "@/lib/useChain";
import { useCtx } from "@/lib/useChain";
import { ActionButton } from "./ActionButton";
import { ErrorBox } from "./Status";

/**
 * Stake input, Back / Fade and the book of one open combo round, read from devnet.
 * Deposits are on only while the round is open and its start is in the future.
 */
export function ComboBetPanel({
  chain,
  chainError,
  now,
  idPrefix,
}: {
  chain: ComboOnChain | undefined;
  chainError: string | undefined;
  now: number | null;
  idPrefix: string;
}) {
  const ctx = useCtx();
  const [text, setText] = useState("10");
  const round = chain?.round ?? null;
  const book = chain?.book ?? null;

  let amount: bigint | null = null;
  let inputError: string | null = null;
  try {
    amount = parseUsdcInput(text);
  } catch (e) {
    inputError = e instanceof Error ? e.message : String(e);
  }

  const open = round !== null && round.status === "open" && now !== null && now < round.startTs;
  const canBet = ctx !== null && amount !== null && open;
  const bet = (side: Side) => async () => {
    if (!ctx) throw new Error("Connect a wallet first.");
    if (amount === null) throw new Error(inputError ?? "Invalid amount.");
    if (!chain) throw new Error("The round is not loaded yet.");
    return depositCombo(ctx, { round: chain.address, side, amount });
  };
  const preview = (side: Side) =>
    round && amount !== null ? previewMatch(side, amount, round.backTotal, round.fadeTotal) : null;
  const inputId = `${idPrefix}-stake`;

  return (
    <div className="stack" style={{ gap: "0.6rem" }}>
      <ErrorBox error={chainError} />
      {chain && round === null && (
        <ErrorBox error={`Combo round ${chain.address.toBase58()} is not on devnet. Deposits are off.`} />
      )}
      <div>
        <label htmlFor={inputId}>Stake (test USDC)</label>
        <input
          id={inputId}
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
      {round && !open && round.status === "open" && (
        <p className="small muted" style={{ margin: 0 }}>Deposits closed at the start. The keeper starts the round next.</p>
      )}
      {round && (
        <div className="book">
          {(["back", "fade"] as const).map((side) => {
            const total = side === "back" ? round.backTotal : round.fadeTotal;
            const count = side === "back" ? book?.backCount : book?.fadeCount;
            const house = side === "back" ? book?.houseBack : book?.houseFade;
            const p = open ? preview(side) : null;
            return (
              <div key={side}>
                <div className="stat-label">{side === "back" ? "Back" : "Fade"}</div>
                <strong>{count ?? "…"}</strong> wallet{count === 1 ? "" : "s"} · {formatUsdc(total)}
                {house && (
                  <div className="small muted">
                    house deposited {formatUsdc(house.deposited)}, matched {formatUsdc(house.matched)}
                  </div>
                )}
                {p && (
                  <div className="small muted">
                    your {formatUsdc(amount ?? 0n)} would match {formatUsdc(p.matched)}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      {book && book.houseBack === null && (
        <p className="small muted" style={{ margin: 0 }}>House wallet not configured (NEXT_PUBLIC_HOUSE_WALLET).</p>
      )}
      {chain && round && (
        <p className="small muted" style={{ margin: 0 }}>
          Book read from the round account on devnet:{" "}
          <a href={explorerAddressUrl(chain.address.toBase58())} target="_blank" rel="noreferrer" className="mono">
            {chain.address.toBase58().slice(0, 6)}…
          </a>
          . Unmatched stake is refunded in full.
        </p>
      )}
    </div>
  );
}
