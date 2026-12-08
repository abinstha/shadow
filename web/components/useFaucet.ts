"use client";

import { useState } from "react";
import { useWalletModal } from "@solana/wallet-adapter-react-ui";
import { FAUCET_MAX, faucet } from "@/lib/program";
import { bumpChainVersion } from "@/lib/refresh";
import { explorerTxUrl } from "@/lib/solana";
import { useCtx } from "@/lib/useChain";
import { useToast } from "./ui/Toast";

/** Mint 1,000 devnet test USDC to the connected wallet; opens the wallet picker if none is connected. */
export function useFaucet() {
  const ctx = useCtx();
  const { setVisible } = useWalletModal();
  const toast = useToast();
  const [busy, setBusy] = useState(false);

  const run = async () => {
    if (busy) return;
    if (!ctx) return setVisible(true);
    setBusy(true);
    try {
      const sig = await faucet(ctx, FAUCET_MAX);
      bumpChainVersion();
      toast({ title: "Got 1,000 test USDC", link: { href: explorerTxUrl(sig), label: "View transaction", external: true } });
    } catch (e) {
      const text = e instanceof Error ? e.message : String(e);
      // declining in the wallet is the user's choice, not an error
      if (!/rejected the transaction/i.test(text)) toast({ title: "Couldn't get test USDC", body: text, tone: "error" });
    } finally {
      setBusy(false);
    }
  };
  return { run, busy, connected: ctx !== null };
}
