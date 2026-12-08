// A group's value over time from its members' equity histories. Pure: no React, no network.

import type { TraderPoint } from "./api";

export type GroupPoint = { ts: number; pct: number };

/**
 * Sum of member equity at every timestamp any member reported, % change from the first point.
 * Each member's equity carries forward between its points. The curve starts once every member that has
 * any data has reported, so the sum never jumps because a member joined late. Members with no points are left out.
 */
export function groupValue(histories: TraderPoint[][]): GroupPoint[] {
  const series = histories.filter((h) => h.length > 0).map((h) => [...h].sort((a, b) => a.ts - b.ts));
  if (series.length === 0) return [];
  const start = Math.max(...series.map((h) => h[0].ts));
  const stamps = [...new Set(series.flatMap((h) => h.map((p) => p.ts)))].filter((t) => t >= start).sort((a, b) => a - b);
  const idx = series.map(() => 0);
  const sums = stamps.map((ts) =>
    series.reduce((total, h, i) => {
      while (idx[i] + 1 < h.length && h[idx[i] + 1].ts <= ts) idx[i]++;
      return total + Number(h[idx[i]].equity) / 1e6;
    }, 0),
  );
  const base = sums[0];
  if (!(base > 0)) return [];
  return stamps.map((ts, i) => ({ ts, pct: (sums[i] / base - 1) * 100 }));
}
