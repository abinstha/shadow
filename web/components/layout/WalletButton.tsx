"use client";

import dynamic from "next/dynamic";

const LABELS = {
  "no-wallet": "Connect wallet",
  "has-wallet": "Connect",
  connecting: "Connecting…",
  "copy-address": "Copy address",
  copied: "Copied",
  "change-wallet": "Change wallet",
  disconnect: "Disconnect",
} as const;

// The wallet button reads wallet state that only exists in the browser.
// The adapter's own dropdown handles copy, change and disconnect; SiteHeader.module.css restyles it.
export const WalletButton = dynamic(
  async () => {
    const { BaseWalletMultiButton } = await import("@solana/wallet-adapter-react-ui");
    const Button = () => <BaseWalletMultiButton labels={LABELS} />;
    return Button;
  },
  { ssr: false, loading: () => <button type="button" className="wallet-adapter-button" disabled>Connect wallet</button> },
);
