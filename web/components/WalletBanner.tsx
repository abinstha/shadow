"use client";

import { formatUsdc } from "@/lib/format";
import { useWalletStatus } from "@/lib/useChain";
import { FaucetButton } from "./FaucetButton";

/** Fee and rent for a deposit: well under 0.01 SOL. Below this the banner asks for devnet SOL. */
const MIN_LAMPORTS = 10_000_000;

/**
 * Shows what blocks the wallet from betting: wrong network, no devnet SOL for fees,
 * or no test USDC (with the faucet button). Shows nothing when all is fine.
 */
export function WalletBanner() {
  const st = useWalletStatus();
  if (!st.connected) {
    return (
      <div className="alert alert-warn banner" role="status">
        <span>
          Connect a wallet to bet. <strong>Solflare</strong> is listed first. Set it to <strong>Devnet</strong>: Shadow uses
          test USDC on Solana devnet only.
        </span>
      </div>
    );
  }
  if (st.error) {
    return (
      <div className="alert alert-error" role="alert">
        Could not read your wallet on devnet: {st.error}
      </div>
    );
  }
  const d = st.data;
  if (!d) return null;
  const problems: React.ReactNode[] = [];
  if (!d.rpcIsDevnet) {
    problems.push(
      <span key="rpc">
        <strong>Wrong network:</strong> the app RPC is not Solana devnet. Set <code>NEXT_PUBLIC_RPC_URL</code> to a devnet RPC.
      </span>,
    );
  }
  if (d.walletSupportsDevnet === false) {
    problems.push(
      <span key="wallet">
        <strong>Wrong network:</strong> your wallet does not offer Solana devnet. Switch the wallet to Devnet.
      </span>,
    );
  }
  if (d.solLamports !== null && d.solLamports < MIN_LAMPORTS) {
    problems.push(
      <span key="sol">
        <strong>No devnet SOL for fees</strong> ({(d.solLamports / 1e9).toFixed(4)} SOL). Get some at{" "}
        <a href="https://faucet.solana.com" target="_blank" rel="noreferrer">
          faucet.solana.com
        </a>
        .
      </span>,
    );
  }
  const noUsdc = d.usdc === null || d.usdc === 0n;
  if (problems.length === 0 && !noUsdc) return null;
  return (
    <div className="alert alert-warn stack" role="status" style={{ gap: "0.5rem" }}>
      {problems}
      {noUsdc && (
        <span className="banner">
          <span>
            <strong>No test USDC</strong> {d.usdc === null ? "(no test USDC account yet)" : `(${formatUsdc(0n)})`}. The faucet
            gives you 1,000 free test USDC.
          </span>
          <FaucetButton className="btn-primary" />
        </span>
      )}
    </div>
  );
}
