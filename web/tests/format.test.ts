import { describe, expect, it } from "vitest";
import {
  formatBpsChange,
  formatFixed,
  formatIndex,
  formatReturn,
  formatUsdc,
  formatWeight,
  parseUsdcInput,
} from "../lib/format";

describe("formatFixed", () => {
  it("rounds half away from zero and groups thousands", () => {
    expect(formatFixed(1_234_567_890n, 6, 2)).toBe("1,234.57");
    expect(formatFixed(-1_005_000n, 6, 2)).toBe("-1.01");
    expect(formatFixed(4_999n, 6, 2)).toBe("0.00");
  });
  it("does not print -0.00", () => {
    expect(formatFixed(-1n, 6, 2)).toBe("0.00");
  });
  it("rejects dp above the scale", () => {
    expect(() => formatFixed(1n, 2, 3)).toThrow(/dp 3 > decimals 2/);
  });
});

describe("domain formatters", () => {
  it("formats USDC base units", () => expect(formatUsdc(12_500_000n)).toBe("12.50 USDC"));
  it("formats index value at 1e9", () => expect(formatIndex(1_023_456_789n)).toBe("1.0235"));
  it("formats return at 1e9 as percent", () => {
    expect(formatReturn(50_000_000n)).toBe("+5.00%");
    expect(formatReturn(-123_400_000n)).toBe("-12.34%");
  });
  it("formats bps change", () => {
    expect(formatBpsChange(123)).toBe("+1.23%");
    expect(formatBpsChange(-5)).toBe("-0.05%");
  });
  it("formats weight bps as leverage", () => expect(formatWeight(15_000)).toBe("1.50x"));
});

describe("parseUsdcInput", () => {
  it("parses decimals into base units", () => {
    expect(parseUsdcInput("12.5")).toBe(12_500_000n);
    expect(parseUsdcInput(" 7 ")).toBe(7_000_000n);
    expect(parseUsdcInput("0.000001")).toBe(1n);
  });
  it("rejects bad input with a reason", () => {
    expect(() => parseUsdcInput("")).toThrow(/Enter an amount/);
    expect(() => parseUsdcInput("-1")).toThrow(/digits/);
    expect(() => parseUsdcInput("1e3")).toThrow(/digits/);
    expect(() => parseUsdcInput("0.0000001")).toThrow(/6 decimal/);
    expect(() => parseUsdcInput("0")).toThrow(/greater than zero/);
    expect(() => parseUsdcInput("18446744073709.551616")).toThrow(/u64/);
  });
});

describe("trader units", () => {
  it("formats signed USD at 1e6", async () => {
    const { formatUsd, formatBaseSize } = await import("../lib/format");
    expect(formatUsd(-1_234_560_000n)).toBe("-$1,234.56");
    expect(formatUsd(4_000n)).toBe("$0.00");
    expect(formatBaseSize(-150_000_000n)).toBe("-1.5000");
  });
  it("shows a dash for a missing 24h change", () => expect(formatBpsChange(null)).toBe("–"));
});
