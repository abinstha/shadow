// Which round the front page shows. Pure functions over API rounds, for tests.

import type { Round } from "./api";

/** The open round that starts soonest and still takes deposits (start in the future). */
export function nextOpenRound(rounds: Round[], now: number): Round | null {
  const open = rounds.filter((r) => r.status === "open" && r.startTs > now).sort((a, b) => a.startTs - b.startTs);
  return open[0] ?? null;
}

/** The live round that ends soonest. Its end may be in the past while it waits for settle. */
export function liveRoundEndingFirst(rounds: Round[]): Round | null {
  const live = rounds.filter((r) => r.status === "live").sort((a, b) => a.endTs - b.endTs);
  return live[0] ?? null;
}

/** Open rounds whose start passed but the keeper has not started yet. */
export function startingRounds(rounds: Round[], now: number): Round[] {
  return rounds.filter((r) => r.status === "open" && r.startTs <= now);
}

const RET_ONE = 1_000_000_000n;

/** r = I / I_start - 1 at scale 1e9 (truncated). Display only. */
export function liveReturn(start: bigint, now: bigint): bigint | null {
  if (start <= 0n) return null;
  return ((now - start) * RET_ONE) / start;
}
