"use client";

import { useState, type ReactNode } from "react";
import { bumpChainVersion } from "@/lib/refresh";
import { explorerTxUrl } from "@/lib/solana";

/**
 * Runs a transaction and shows its confirmed signature with an explorer link,
 * or its error. Errors are never hidden. After success, chain reads reload.
 */
export function ActionButton({
  run,
  children,
  className,
  disabled,
  doneLabel = "Confirmed",
}: {
  run: () => Promise<string>;
  children: ReactNode;
  className?: string;
  disabled?: boolean;
  doneLabel?: string;
}) {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ ok: true; sig: string } | { ok: false; text: string } | null>(null);
  const onClick = async () => {
    setBusy(true);
    setResult(null);
    try {
      const sig = await run();
      setResult({ ok: true, sig });
      bumpChainVersion();
    } catch (e) {
      setResult({ ok: false, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <span className="stack" style={{ gap: "0.4rem" }}>
      <button className={className} onClick={onClick} disabled={disabled || busy}>
        {busy ? "Waiting for wallet and network…" : children}
      </button>
      {result?.ok === true && (
        <span role="status" className="alert alert-ok">
          {doneLabel}:{" "}
          <a href={explorerTxUrl(result.sig)} target="_blank" rel="noreferrer" className="mono" title={result.sig}>
            {result.sig.slice(0, 8)}…{result.sig.slice(-8)}
          </a>{" "}
          (Solana Explorer, devnet)
        </span>
      )}
      {result?.ok === false && (
        <span role="alert" className="alert alert-error">
          {result.text}
        </span>
      )}
    </span>
  );
}
