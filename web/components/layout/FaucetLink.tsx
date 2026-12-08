"use client";

import { useFaucet } from "../useFaucet";
import { DropIcon } from "../ui/icons";
import s from "./SiteHeader.module.css";

/** Header link: "Get test USDC". A compact icon button on phones. */
export function FaucetLink() {
  const { run, busy } = useFaucet();
  return (
    <button type="button" className={s.ghost} onClick={run} aria-busy={busy || undefined} aria-label={busy ? "Sending…" : "Get test USDC"}>
      {busy ? <span className="spin" aria-hidden="true" /> : <DropIcon aria-hidden="true" />}
      <span className={s.txt}>{busy ? "Sending…" : "Get test USDC"}</span>
    </button>
  );
}
