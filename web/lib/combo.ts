// Round 3 open combos: pure rules and the Feed account decoder. No network.
// Constants mirror programs/shadow/src/constants.rs; the program is the source of truth.

import { PublicKey } from "@solana/web3.js";
import idlJson from "./idl/shadow.json";

export const STEP_SECS = 60;
/** Fewest and most traders in one combo (COMBO_MIN_MEMBERS, COMBO_MAX_MEMBERS). */
export const COMBO_MIN_MEMBERS = 5;
export const COMBO_MAX_MEMBERS = 10;
/** Most traders in the universe (UNIVERSE_MAX). */
export const UNIVERSE_MAX = 20;
/** Combo round length bounds (COMBO_MIN_SECS, COMBO_MAX_SECS). */
export const COMBO_MIN_SECS = 300;
export const COMBO_MAX_SECS = 1_200;
/** Latest start open_combo_round accepts: now + 3,600 s (COMBO_MAX_LEAD_SECS). */
export const COMBO_MAX_LEAD_SECS = 3_600;
/** The lengths the builder offers. */
export const COMBO_DURATIONS = [300, 600, 1_200] as const;
/**
 * The builder's earliest start is now + 60 s, so the wallet has time to sign and the
 * transaction lands before start_ts (the program needs start_ts > cluster time).
 */
export const START_MARGIN_SECS = 60;

/** Preset combos the keeper opens every period (PLAN.md, Round 3 keeper). Front-page order. */
export const PRESET_COMBOS = ["Top 10", "Top 5", "Biggest longs", "Biggest shorts"] as const;

/** Why a combo needs at least 5 traders, in the builder's words. */
export const MIN_MEMBERS_REASON =
  "at least 5 different owners so no single trader can move it";

/**
 * Sorted, checked universe slots for a combo. Throws a readable error for fewer
 * than 5 or more than 10 traders, duplicates, or a slot outside the universe.
 */
export function normalizeMembers(slots: number[], universeLen: number): number[] {
  for (const s of slots) {
    if (!Number.isInteger(s) || s < 0 || s > 255) throw new Error(`${s} is not a universe slot.`);
  }
  const sorted = [...slots].sort((a, b) => a - b);
  for (let i = 1; i < sorted.length; i++) {
    if (sorted[i] === sorted[i - 1]) throw new Error(`Trader slot ${sorted[i]} is picked twice.`);
  }
  if (sorted.length < COMBO_MIN_MEMBERS) {
    throw new Error(`pick at least ${COMBO_MIN_MEMBERS} traders (${MIN_MEMBERS_REASON}); you picked ${sorted.length}.`);
  }
  if (sorted.length > COMBO_MAX_MEMBERS) {
    throw new Error(`pick at most ${COMBO_MAX_MEMBERS} traders; you picked ${sorted.length}.`);
  }
  for (const s of sorted) {
    if (s >= universeLen) throw new Error(`Trader slot ${s} is not in the universe (it has ${universeLen} traders).`);
  }
  return sorted;
}

/** The next `count` step-aligned start times at or after now + 60 s. */
export function startOptions(now: number, count = 3): number[] {
  const first = Math.ceil((now + START_MARGIN_SECS) / STEP_SECS) * STEP_SECS;
  return Array.from({ length: count }, (_, i) => first + i * STEP_SECS);
}

/** open_combo_round's start rules: step-aligned, after now, at most 1 h ahead. */
export function checkComboStart(startTs: number, now: number): void {
  if (!Number.isSafeInteger(startTs) || startTs % STEP_SECS !== 0) {
    throw new Error(`Start ${startTs} is not on a 60-second step.`);
  }
  if (startTs <= now) throw new Error("The start time must be in the future. Pick a later start.");
  if (startTs > now + COMBO_MAX_LEAD_SECS) throw new Error("A combo round can start at most 1 hour ahead.");
}

/** open_combo_round's duration rule: a multiple of 60 in [300, 1200]. */
export function checkComboDuration(secs: number): void {
  if (!Number.isSafeInteger(secs) || secs < COMBO_MIN_SECS || secs > COMBO_MAX_SECS) {
    throw new Error("A combo round lasts 5 to 20 minutes.");
  }
  if (secs % STEP_SECS !== 0) throw new Error("A combo round lasts whole minutes.");
}

export type Direction = "long" | "short" | "flat";
export function directionOf(weightBps: number): Direction {
  return weightBps > 0 ? "long" : weightBps < 0 ? "short" : "flat";
}

// ---------------------------------------------------------------- Feed account

/** 8-byte discriminator + the repr(C) Feed body (programs/shadow/src/state.rs). */
export const FEED_ACCOUNT_LEN = 9_416;
const FEED_DISCRIMINATOR: number[] = (() => {
  const a = (idlJson.accounts as { name: string; discriminator: number[] }[]).find((x) => x.name === "Feed");
  if (!a) throw new Error("lib/idl/shadow.json has no Feed account: copy the IDL of the deployed program.");
  return a.discriminator;
})();

// Body offsets (after the discriminator): universe [Pubkey; 20] at 0, universe_len u64
// at 640, universe_epoch u64 at 648, last_ts i64 at 656, last_publish_times [i64; 3]
// at 664, active_rounds u64 at 688, then the ring.
const OFF = { universe: 8, len: 648, epoch: 656, lastTs: 664, publish: 672, active: 696 } as const;

/** The Feed header: universe, epoch, last posted step and active combo rounds. */
export type ChainFeed = {
  universe: PublicKey[];
  universeLen: number;
  universeEpoch: bigint;
  /** Last post_feed step; 0 = none yet. */
  lastTs: number;
  lastPublishTimes: [number, number, number];
  activeRounds: bigint;
};

function safeNum(v: bigint, field: string): number {
  const n = Number(v);
  if (!Number.isSafeInteger(n)) throw new Error(`Feed ${field} is not a safe integer: ${v}`);
  return n;
}

/** Decodes the zero-copy Feed account data. Throws on a wrong discriminator, length or universe_len. */
export function decodeFeed(data: Uint8Array): ChainFeed {
  if (data.length !== FEED_ACCOUNT_LEN) {
    throw new Error(`Feed account has ${data.length} bytes, expected ${FEED_ACCOUNT_LEN}.`);
  }
  for (let i = 0; i < 8; i++) {
    if (data[i] !== FEED_DISCRIMINATOR[i]) throw new Error("This is not a Feed account (discriminator differs).");
  }
  const v = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const len = v.getBigUint64(OFF.len, true);
  if (len > BigInt(UNIVERSE_MAX)) throw new Error(`Feed universe_len ${len} is above ${UNIVERSE_MAX}.`);
  const universeLen = Number(len);
  const universe = Array.from(
    { length: universeLen },
    (_, i) => new PublicKey(data.subarray(OFF.universe + 32 * i, OFF.universe + 32 * (i + 1))),
  );
  const pt = (k: number) => safeNum(v.getBigInt64(OFF.publish + 8 * k, true), `last_publish_times[${k}]`);
  return {
    universe,
    universeLen,
    universeEpoch: v.getBigUint64(OFF.epoch, true),
    lastTs: safeNum(v.getBigInt64(OFF.lastTs, true), "last_ts"),
    lastPublishTimes: [pt(0), pt(1), pt(2)],
    activeRounds: v.getBigUint64(OFF.active, true),
  };
}

/** The rounds a preset card shows: the next open round (start in the future) and the live round ending first. */
export type PresetRounds<T> = { name: string; next: T | null; live: T | null };

export function pickPresetRounds<T extends { name: string | null; startTs: number; endTs: number }>(
  open: T[],
  live: T[],
  now: number,
): PresetRounds<T>[] {
  return PRESET_COMBOS.map((name) => {
    const next = open.filter((c) => c.name === name && c.startTs > now).sort((a, b) => a.startTs - b.startTs)[0] ?? null;
    const l = live.filter((c) => c.name === name).sort((a, b) => a.endTs - b.endTs)[0] ?? null;
    return { name, next, live: l };
  });
}
