// Display helpers for combo rounds, shared by the home and explore pages. Pure: no React, no network.

import type { ComboSummary, UniverseTrader, Weights } from "./api";
import { ASSETS } from "./config";

/** Open rounds of one preset (null = player-made) that still take deposits, soonest first. */
export function upcoming(open: ComboSummary[] | undefined, name: string | null, now: number | null, count: number): ComboSummary[] {
  if (!open || now === null) return [];
  return open
    .filter((c) => c.name === name && c.startTs > now)
    .sort((a, b) => a.startTs - b.startTs)
    .slice(0, count);
}

/** One entry per combo (same preset, or same members): its soonest open round and how many more are queued. */
export function groupCombos(open: ComboSummary[] | undefined, now: number | null): { next: ComboSummary; later: number }[] {
  if (!open || now === null) return [];
  const groups = new Map<string, ComboSummary[]>();
  for (const c of open) {
    if (c.startTs <= now) continue;
    const key = c.name ?? c.members.join("-");
    groups.set(key, [...(groups.get(key) ?? []), c]);
  }
  return [...groups.values()]
    .map((g) => g.sort((a, b) => a.startTs - b.startTs))
    .map((g) => ({ next: g[0], later: g.length - 1 }))
    .sort((a, b) => a.next.startTs - b.next.startTs);
}

/** Average SOL/BTC/ETH weight (bps) of the given universe slots; unknown slots count as flat. */
export function avgWeights(slots: number[], universe: UniverseTrader[] | undefined): Weights {
  const rows = slots.map((s) => universe?.find((u) => u.slot === s)?.weightsBps ?? [0, 0, 0]);
  const n = rows.length || 1;
  return [0, 1, 2].map((i) => rows.reduce((t, r) => t + r[i], 0) / n) as Weights;
}

/** The asset the group leans on most, if any weight is at least 0.05x. */
export function lean(w: Weights): { asset: (typeof ASSETS)[number]; long: boolean } | null {
  let best = -1;
  for (let i = 0; i < 3; i++) if (Math.abs(w[i]) >= 500 && (best < 0 || Math.abs(w[i]) > Math.abs(w[best]))) best = i;
  return best < 0 ? null : { asset: ASSETS[best], long: w[best] > 0 };
}

/** "Short BTC 2.89×, long SOL 0.58×" (biggest first, weights under 0.05x left out). */
export function stanceText(w: Weights): string {
  const parts = ASSETS.map((a, i) => [a, w[i] / 10_000] as const)
    .filter(([, v]) => Math.abs(v) >= 0.05)
    .sort((a, b) => Math.abs(b[1]) - Math.abs(a[1]))
    .map(([a, v]) => `${v > 0 ? "long" : "short"} ${a} ${Math.abs(v).toFixed(2)}×`);
  return parts.length ? parts.join(", ").replace(/^./, (c) => c.toUpperCase()) : "Flat right now";
}

export const traderKeys = (slots: number[], universe: UniverseTrader[] | undefined) =>
  slots.map((s) => universe?.find((u) => u.slot === s)?.pubkey ?? `slot-${s}`);

/** Combined equity of the members in USD (traders out of the active set count as 0). */
export function equityUsd(slots: number[], universe: UniverseTrader[] | undefined): number {
  return slots.reduce((t, s) => t + Number(universe?.find((u) => u.slot === s)?.equity ?? 0n) / 1e6, 0);
}

/** "$65.8K", "$6.42M", "$870". */
export function usdShort(n: number): string {
  if (n >= 1e6) return `$${(n / 1e6).toFixed(2)}M`;
  if (n >= 1e4) return `$${(n / 1e3).toFixed(1)}K`;
  return `$${Math.round(n).toLocaleString("en-US")}`;
}

/** "23:05" in the viewer's time zone. */
export const hhmm = (unix: number) => new Date(unix * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

/** "3:09" (minutes:seconds), never negative. */
export function mss(secs: number): string {
  const s = Math.max(0, Math.floor(secs));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}
