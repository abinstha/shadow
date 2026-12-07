"use client";

import { ActionButton } from "./ActionButton";
import { FAUCET_MAX, faucet } from "@/lib/program";
import { useCtx } from "@/lib/useChain";

/** Mints 1,000 devnet test USDC from the program faucet to the connected wallet. */
export function FaucetButton({ className }: { className?: string }) {
  const ctx = useCtx();
  return (
    <ActionButton
      className={className}
      disabled={!ctx}
      doneLabel="1,000 test USDC sent"
      run={async () => {
        if (!ctx) throw new Error("Connect a wallet first.");
        return faucet(ctx, FAUCET_MAX);
      }}
    >
      {ctx ? "Get 1,000 test USDC" : "Faucet (connect wallet)"}
    </ActionButton>
  );
}
