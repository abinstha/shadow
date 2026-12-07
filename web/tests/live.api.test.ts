// Contract test against a running crates/api. Skipped unless SHADOW_LIVE_API=1.
// Run: SHADOW_LIVE_API=1 SHADOW_TEST_OWNER=<wallet with positions> pnpm test
import { describe, expect, it } from "vitest";
import { api } from "../lib/api";

const live = process.env.SHADOW_LIVE_API === "1";

describe.runIf(live)("live crates/api contract", () => {
  it("decodes every endpoint", async () => {
    const indexes = await api.indexes();
    expect(indexes.length).toBeGreaterThan(0);
    const ix = indexes[0];
    const to = Math.floor(Date.now() / 1000);
    const hist = await api.indexHistory(ix.id, to - 86_400, to);
    const rounds = await api.rounds(ix.id);
    const trader = await api.trader(ix.members[0]);
    const thist = await api.traderHistory(ix.members[0], to - 86_400, to);
    const stats = await api.stats();
    const owner = process.env.SHADOW_TEST_OWNER;
    const positions = owner ? await api.positions(owner) : [];
    console.log({
      indexes: indexes.length,
      history: hist.length,
      rounds: rounds.length,
      statuses: [...new Set(rounds.map((r) => r.status))],
      traderPositions: trader.positions.length,
      traderHistory: thist.length,
      stats,
      positions: positions.length,
      nullMatched: positions.filter((p) => p.matched === null).length,
      settled: positions.filter((p) => p.payout !== null).length,
    });
  });

  it("decodes the combo endpoints (Round 3)", async () => {
    const universe = await api.universe();
    const [open, live, settled] = await Promise.all([api.combos("open"), api.combos("live"), api.combos("settled")]);
    const any = [...live, ...settled, ...open][0];
    const history = any ? await api.comboHistory(any.round) : [];
    const one = any ? await api.combo(any.round) : null;
    console.log({
      universe: universe.length,
      open: open.length,
      live: live.length,
      settled: settled.length,
      history: history.length,
      one: one?.round ?? null,
    });
    expect(universe.length).toBeLessThanOrEqual(20);
  });
});
