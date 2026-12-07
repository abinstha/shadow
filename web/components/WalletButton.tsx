"use client";

import dynamic from "next/dynamic";

// The multi-button reads wallet state that only exists in the browser.
export const WalletButton = dynamic(
  async () => (await import("@solana/wallet-adapter-react-ui")).WalletMultiButton,
  { ssr: false, loading: () => <button disabled>Wallet</button> },
);
