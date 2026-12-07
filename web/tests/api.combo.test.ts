// Decoders of the Round 3 read API (PLAN.md "API additions").
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../lib/api";

function mockFetch(status: number, body: unknown) {
  const f = vi.fn(async () => new Response(typeof body === "string" ? body : JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", f);
  return f;
}

afterEach(() => vi.unstubAllGlobals());

const ROUND = "8NNRHUZLtE12KADBcEbvVA2GFWwFJV5J1zB33gCRwQUB";

describe("GET /universe", () => {
  it("decodes slots, equity, weights and net exposure", async () => {
    mockFetch(200, [
      { slot: 0, pubkey: "P0", authority: "A0", equity: "1500000000", weights_bps: [12000, -500, 0], net_exposure_bps: 11500 },
      { slot: 1, pubkey: "P1", authority: "A1", equity: null, weights_bps: [0, 0, -3000], net_exposure_bps: 3000 },
    ]);
    const u = await api.universe();
    expect(u).toEqual([
      { slot: 0, pubkey: "P0", authority: "A0", equity: 1_500_000_000n, weightsBps: [12000, -500, 0], netExposureBps: 11500 },
      { slot: 1, pubkey: "P1", authority: "A1", equity: null, weightsBps: [0, 0, -3000], netExposureBps: 3000 },
    ]);
  });

  it("rejects a slot outside 0..19", async () => {
    mockFetch(200, [{ slot: 20, pubkey: "P", equity: "1", weights_bps: [0, 0, 0], net_exposure_bps: 0 }]);
    await expect(api.universe()).rejects.toThrow(/\/universe\[0\]\.slot: expected a universe slot 0\.\.19/);
  });
});

describe("GET /combos", () => {
  const row = {
    round: ROUND,
    members: [0, 1, 2, 3, 4],
    name: "Top 5",
    start_ts: 1_800_000_000,
    end_ts: 1_800_000_600,
    status: "live",
    back_total: "20000000",
    fade_total: "5000000",
    matched_total: "5000000",
    refund_only: false,
    live_ts: 1_800_000_300,
    live_return: "-1234567",
    final_return: null,
  };

  it("decodes a list and sends the status filter", async () => {
    const f = mockFetch(200, [row, { ...row, name: null, status: "Open", live_ts: null, live_return: null }]);
    const out = await api.combos("live");
    expect(String((f.mock.calls[0] as unknown[])[0])).toMatch(/\/combos\?status=live$/);
    expect(out[0]).toEqual({
      round: ROUND,
      members: [0, 1, 2, 3, 4],
      name: "Top 5",
      startTs: 1_800_000_000,
      endTs: 1_800_000_600,
      status: "live",
      backTotal: 20_000_000n,
      fadeTotal: 5_000_000n,
      matchedTotal: 5_000_000n,
      refundOnly: false,
      liveTs: 1_800_000_300,
      liveReturn: -1_234_567n,
      finalReturn: null,
    });
    expect(out[1].name).toBeNull();
    expect(out[1].status).toBe("open");
  });

  it("decodes one combo and its history", async () => {
    mockFetch(200, row);
    expect((await api.combo(ROUND)).round).toBe(ROUND);
    mockFetch(200, [{ ts: 1_800_000_060, value: "1001000000" }]);
    expect(await api.comboHistory(ROUND)).toEqual([{ ts: 1_800_000_060, value: 1_001_000_000n }]);
  });

  it("names the field when members are not slots", async () => {
    mockFetch(200, [{ ...row, members: ["a"] }]);
    await expect(api.combos("open")).rejects.toThrow(/members\[0\]: expected a safe integer/);
  });
});

describe("GET /positions with kind", () => {
  it("decodes index and combo positions", async () => {
    mockFetch(200, [
      { kind: "index", round: null, round_id: 3, index_id: "top10-phoenix", side: "back", amount: "1", matched: null, claimed: false, payout: null },
      { kind: "combo", round: ROUND, round_id: 1_800_000_000, index_id: null, side: "fade", amount: "2", matched: "2", claimed: false, payout: null },
    ]);
    const [a, b] = await api.positions("OWNER");
    expect(a.kind).toBe("index");
    expect(a.indexId).toBe("top10-phoenix");
    expect(a.round).toBeNull();
    expect(b).toMatchObject({ kind: "combo", round: ROUND, roundId: "1800000000", indexId: null, side: "fade", amount: 2n });
  });

  it("rejects a combo position without its round address", async () => {
    mockFetch(200, [{ kind: "combo", round: null, round_id: 1, index_id: null, side: "back", amount: "1", matched: null, claimed: false, payout: null }]);
    await expect(api.positions("OWNER")).rejects.toThrow(/\[0\]\.round: expected a string/);
  });

  it("rejects an unknown kind and an index position without index_id", async () => {
    mockFetch(200, [{ kind: "perp", round_id: 1, index_id: "x", side: "back", amount: "1", matched: null, claimed: false, payout: null }]);
    await expect(api.positions("OWNER")).rejects.toThrow(/kind: unknown position kind "perp"/);
    mockFetch(200, [{ kind: "index", round_id: 1, side: "back", amount: "1", matched: null, claimed: false, payout: null }]);
    await expect(api.positions("OWNER")).rejects.toThrow(/index_id: expected a string or integer id/);
  });
});
