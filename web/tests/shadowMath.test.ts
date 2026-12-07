import { describe, expect, it } from "vitest";
import { matchedAmount, payout, previewMatch } from "../lib/shadowMath";

describe("matchedAmount (PLAN.md rule)", () => {
  it("clamps matched_total - offset into [0, amount]", () => {
    expect(matchedAmount(0n, 100n, 60n)).toBe(60n);
    expect(matchedAmount(50n, 100n, 60n)).toBe(10n);
    expect(matchedAmount(80n, 100n, 60n)).toBe(0n);
    expect(matchedAmount(0n, 100n, 500n)).toBe(100n);
  });
});

describe("previewMatch", () => {
  it("matches only up to the other side's total", () => {
    // back 30, fade 100; new back deposit 100 -> matched_total 100, offset 30 -> matched 70
    expect(previewMatch("back", 100n, 30n, 100n)).toEqual({ offset: 30n, matched: 70n, refund: 30n });
  });
  it("is fully refunded when it queues behind the other side's total", () => {
    expect(previewMatch("fade", 10n, 50n, 200n)).toEqual({ offset: 200n, matched: 0n, refund: 10n });
  });
});

describe("payout", () => {
  const a = 1_000_000n;
  it("Back gets a(1+5r), Fade gets a(1-5r)", () => {
    expect(payout(a, "back", 50_000_000n)).toBe(1_250_000n);
    expect(payout(a, "fade", 50_000_000n)).toBe(750_000n);
  });
  it("stays in [0, 2a]", () => {
    expect(payout(a, "back", 300_000_000n)).toBe(2n * a);
    expect(payout(a, "fade", 300_000_000n)).toBe(0n);
  });
});
