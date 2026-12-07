import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../lib/api";

function mockFetch(status: number, body: unknown) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(typeof body === "string" ? body : JSON.stringify(body), { status })),
  );
}

afterEach(() => vi.unstubAllGlobals());

describe("api decoders", () => {
  it("decodes /indexes with string amounts", async () => {
    mockFetch(200, [{ id: 1, name: "Top 10 by equity", members: ["A", "B"], value: "1000000000", change_24h_bps: -12 }]);
    const out = await api.indexes();
    expect(out).toEqual([{ id: "1", name: "Top 10 by equity", members: ["A", "B"], value: 1_000_000_000n, change24hBps: -12 }]);
  });

  it("decodes rounds with null start_value and final_return", async () => {
    mockFetch(200, [
      { round_id: "7", start_ts: 10, end_ts: 20, status: "Open", back_total: "5", fade_total: "0", matched_total: "0", start_value: null, final_return: null },
    ]);
    const [r] = await api.rounds("1");
    expect(r.status).toBe("open");
    expect(r.startValue).toBeNull();
    expect(r.backTotal).toBe(5n);
  });

  it("names the field when the shape is wrong", async () => {
    mockFetch(200, [{ id: "1", name: "x", members: [], value: 1.5, change_24h_bps: 0 }]);
    await expect(api.indexes()).rejects.toThrow(/\/indexes\[0\]\.value: expected an integer string/);
  });

  it("rejects weight vectors that are not [sol, btc, eth]", async () => {
    mockFetch(200, { pubkey: "P", equity: "1", positions: [], weights_bps: [1, 2] });
    await expect(api.trader("P")).rejects.toThrow(/weights_bps: expected 3 weights/);
  });

  it("surfaces HTTP errors with status and body", async () => {
    mockFetch(500, "db locked");
    await expect(api.stats()).rejects.toThrow(/HTTP 500: db locked/);
  });

  it("surfaces network errors with the URL", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => { throw new TypeError("fetch failed"); }));
    await expect(api.stats()).rejects.toThrow(/GET http:\/\/127\.0\.0\.1:8787\/stats failed: fetch failed/);
  });
});

describe("api nullable fields (crates/api routes.rs)", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("accepts change_24h_bps = null", async () => {
    mockFetch(200, [{ id: "top10-size", name: "x", members: [], value: "1000000000", change_24h_bps: null }]);
    const [ix] = await api.indexes();
    expect(ix.change24hBps).toBeNull();
  });

  it("decodes positions with matched = null before round start", async () => {
    mockFetch(200, [{ round_id: 3, index_id: "top10-size", side: "fade", amount: "5000000", matched: null, claimed: false, payout: null }]);
    const [p] = await api.positions("OWNER");
    expect(p).toEqual({ roundId: "3", indexId: "top10-size", side: "fade", amount: 5_000_000n, matched: null, claimed: false, payout: null });
  });

  it("keeps signed base_size at 1e8 as bigint", async () => {
    mockFetch(200, { pubkey: "P", equity: "-1", positions: [{ asset: "SOL", base_size: "-150000000", notional: "-210000000" }], weights_bps: [1, 2, 3] });
    const t = await api.trader("P");
    expect(t.positions[0].baseSize).toBe(-150_000_000n);
    expect(t.equity).toBe(-1n);
    expect(t.authority).toBeNull();
  });

  it("decodes the optional trader authority (owner wallet)", async () => {
    mockFetch(200, { pubkey: "P", authority: "OWNER", equity: "1", positions: [], weights_bps: [1, 2, 3] });
    expect((await api.trader("P")).authority).toBe("OWNER");
    mockFetch(200, { pubkey: "P", authority: 5, equity: "1", positions: [], weights_bps: [1, 2, 3] });
    await expect(api.trader("P")).rejects.toThrow(/authority: expected a string/);
  });
});
