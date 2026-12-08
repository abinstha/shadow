// Combo display helpers (home and explore): which rounds the bet card and list show, the group's lean, the countdown format.
import { describe, expect, it } from "vitest";
import type { ComboSummary, UniverseTrader } from "../lib/api";
import { avgWeights, groupCombos, lean, mss, stanceText, upcoming } from "../lib/comboView";

const round = (name: string | null, startTs: number, id = `${name}-${startTs}`): ComboSummary => ({
  round: id, members: [0, 1], name, startTs, endTs: startTs + 300, status: "open",
  backTotal: 0n, fadeTotal: 0n, matchedTotal: 0n, refundOnly: false, liveTs: null, liveReturn: null, finalReturn: null,
});
const trader = (slot: number, w: [number, number, number]): UniverseTrader => ({
  slot, pubkey: `pk${slot}`, authority: null, equity: 1n, weightsBps: w, netExposureBps: 0,
});

describe("home helpers", () => {
  it("upcoming: only this preset, only rounds still taking deposits, soonest first, capped", () => {
    const open = [round("Top 10", 900), round("Top 5", 400), round("Top 10", 300), round("Top 10", 600), round(null, 500), round("Top 10", 1200)];
    expect(upcoming(open, "Top 10", 300, 3).map((r) => r.startTs)).toEqual([600, 900, 1200]); // 300 already started
    expect(upcoming(open, null, 0, 3).map((r) => r.startTs)).toEqual([500]);
    expect(upcoming(undefined, "Top 10", 0, 3)).toEqual([]);
    expect(upcoming(open, "Top 10", null, 3)).toEqual([]);
  });

  it("avgWeights averages the members; unknown slots count as flat", () => {
    const u = [trader(0, [10_000, -20_000, 0]), trader(1, [0, -10_000, 4_000])];
    expect(avgWeights([0, 1], u)).toEqual([5_000, -15_000, 2_000]);
    expect(avgWeights([0, 9], u)).toEqual([5_000, -10_000, 0]);
  });

  it("lean picks the biggest weight at or above 0.05x, else none", () => {
    expect(lean([4_700, -6_900, -3_500])).toEqual({ asset: "BTC", long: false });
    expect(lean([12_200, 33_400, 0])).toEqual({ asset: "BTC", long: true });
    expect(lean([499, -499, 0])).toBeNull();
  });

  it("mss formats minutes:seconds and never goes negative", () => {
    expect(mss(189)).toBe("3:09");
    expect(mss(5)).toBe("0:05");
    expect(mss(-3)).toBe("0:00");
  });

  it("groupCombos: one entry per preset or member set, soonest round first, started rounds dropped", () => {
    const custom = (startTs: number, members: number[]) => ({ ...round(null, startTs, `c-${startTs}`), members });
    const open = [round("Top 10", 900), round("Top 10", 600), round("Top 10", 200), custom(700, [1, 2, 3, 4, 5]), custom(800, [1, 2, 3, 4, 5]), custom(650, [2, 3, 4, 5, 6])];
    const g = groupCombos(open, 300);
    expect(g.map((x) => [x.next.round, x.later])).toEqual([["Top 10-600", 1], ["c-650", 0], ["c-700", 1]]);
  });

  it("stanceText lists the biggest positions first and skips tiny ones", () => {
    expect(stanceText([5_800, -28_900, 400])).toBe("Short BTC 2.89×, long SOL 0.58×");
    expect(stanceText([0, 0, 100])).toBe("Flat right now");
  });
});
