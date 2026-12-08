import { describe, expect, it } from "vitest";
import type { TraderPoint } from "./api";
import { groupValue } from "./groupHistory";

const pt = (ts: number, usd: number): TraderPoint => ({ ts, equity: BigInt(usd) * 1_000_000n, weightsBps: [0, 0, 0] });

describe("groupValue", () => {
  it("sums members, carries forward, starts once all members with data have reported", () => {
    const a = [pt(10, 100), pt(20, 110), pt(30, 100)];
    const b = [pt(20, 100), pt(30, 120)];
    const out = groupValue([a, b, []]);
    expect(out.map((p) => p.ts)).toEqual([20, 30]);
    expect(out[0].pct).toBe(0);
    expect(out[1].pct).toBeCloseTo(((100 + 120) / (110 + 100) - 1) * 100);
  });
  it("empty in, empty out", () => expect(groupValue([[], []])).toEqual([]));
});
