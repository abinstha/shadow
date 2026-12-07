import { describe, expect, it } from "vitest";
import type { Round } from "../lib/api";
import { PHOENIX_LEADERBOARD_URL, phoenixTraderUrl } from "../lib/phoenix";
import { liveReturn, liveRoundEndingFirst, nextOpenRound, startingRounds } from "../lib/rounds";
import { formatCountdown } from "../lib/useNow";

const round = (startTs: number, endTs: number, status: Round["status"]): Round => ({
  roundId: String(startTs),
  startTs,
  endTs,
  status,
  backTotal: 0n,
  fadeTotal: 0n,
  matchedTotal: 0n,
  startValue: status === "open" ? null : 1_000_000_000n,
  finalReturn: null,
});

describe("front-page round picks", () => {
  const rounds = [
    round(1_000, 1_300, "settled"),
    round(1_300, 1_600, "live"),
    round(1_600, 1_900, "live"),
    round(1_900, 2_200, "open"), // start passed at now = 2_000: waits for the keeper
    round(2_200, 2_500, "open"),
    round(2_500, 2_800, "open"),
  ];
  it("next open round is the soonest one that still takes deposits", () => {
    expect(nextOpenRound(rounds, 2_000)?.startTs).toBe(2_200);
    expect(nextOpenRound(rounds, 2_200)?.startTs).toBe(2_500); // deposits close at start_ts
    expect(nextOpenRound(rounds, 2_500)).toBeNull();
  });
  it("live round that ends first", () => {
    expect(liveRoundEndingFirst(rounds)?.startTs).toBe(1_300);
    expect(liveRoundEndingFirst([])).toBeNull();
  });
  it("open rounds past their start are 'starting'", () => {
    expect(startingRounds(rounds, 2_000).map((r) => r.startTs)).toEqual([1_900]);
  });
  it("live return", () => {
    expect(liveReturn(1_000_000_000n, 1_010_000_000n)).toBe(10_000_000n);
    expect(liveReturn(0n, 1n)).toBeNull();
  });
  it("countdown text", () => {
    expect(formatCountdown(3_725)).toBe("1h 02m 05s");
    expect(formatCountdown(249)).toBe("4m 09s");
    expect(formatCountdown(12)).toBe("12s");
    expect(formatCountdown(-5)).toBe("0s");
  });
});

describe("Phoenix links", () => {
  it("per-trader portfolio view when the owner wallet is known", () => {
    expect(phoenixTraderUrl("7UiB7CGWmivtjkns8TAwWnTZiERLbGNxBeCkBDdqtbKt")).toBe(
      "https://www.phoenix.trade/portfolio?ghost=7UiB7CGWmivtjkns8TAwWnTZiERLbGNxBeCkBDdqtbKt",
    );
  });
  it("null without a valid owner wallet (the UI then links the leaderboard)", () => {
    expect(phoenixTraderUrl(null)).toBeNull();
    expect(phoenixTraderUrl("not a key")).toBeNull();
    expect(PHOENIX_LEADERBOARD_URL).toBe("https://www.phoenix.trade/leaderboard");
  });
});
