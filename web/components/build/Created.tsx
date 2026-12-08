"use client";

import { useEffect, useState } from "react";
import { Button } from "../ui/Button";
import s from "./Build.module.css";

/** After opening: the share link with a copy button, and a way to the round page. */
export function Created({ round, opened }: { round: string; opened: boolean }) {
  // only rendered after a transaction in the browser, so window is there
  const link = `${window.location.origin}/combo/${round}`;
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(link);
      setCopied(true);
    } catch {
      // clipboard blocked: the field is selectable, so select it for a manual copy
      document.getElementById("share-link")?.focus();
    }
  };

  return (
    <div className={`${s.created} rise`} role="status">
      <div>
        <b>{opened ? "Your combo is open." : "You're in the round."}</b>
        <p>Share it so others can Back or Fade.</p>
      </div>
      <div className={s.share}>
        <input id="share-link" readOnly value={link} aria-label="Round link" onFocus={(e) => e.currentTarget.select()} />
        <Button variant="light" onClick={copy}>{copied ? "Copied" : "Copy"}</Button>
        <Button href={`/combo/${round}`}>View round</Button>
      </div>
    </div>
  );
}
