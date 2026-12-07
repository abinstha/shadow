// Typed client for the Shadow read API (crates/api). Every response is validated;
// a shape mismatch throws an error that names the endpoint and the field.

import { API_URL } from "./config";
import type { Side } from "./shadowMath";

export type IndexSummary = {
  id: string;
  name: string;
  members: string[];
  value: bigint; // scale 1e9
  /** null when the history does not reach back 24 h. */
  change24hBps: number | null;
};
export type IndexPoint = { ts: number; value: bigint };
export type RoundStatus = "open" | "live" | "settled";
export type Round = {
  roundId: string;
  startTs: number;
  endTs: number;
  status: RoundStatus;
  backTotal: bigint;
  fadeTotal: bigint;
  matchedTotal: bigint;
  startValue: bigint | null;
  finalReturn: bigint | null; // scale 1e9
};
export type TraderPosition = {
  asset: string;
  baseSize: bigint; // signed, 1e8
  notional: bigint; // signed USD at 1e6
};
export type Weights = [number, number, number];
export type Trader = {
  pubkey: string;
  /** Owner wallet of the Phoenix trader account; null when the API does not send it. */
  authority: string | null;
  equity: bigint; // signed USD at 1e6
  positions: TraderPosition[];
  weightsBps: Weights;
};
export type TraderPoint = { ts: number; equity: bigint; weightsBps: Weights };
export type PositionKind = "index" | "combo";
export type UserPosition = {
  /** undefined when the API does not send `kind` (before Round 3). */
  kind?: PositionKind;
  /** Combo positions: the ComboRound address; null (or absent before Round 3) for index positions. */
  round?: string | null;
  /** Index round id; for combo positions the round start (start_ts). */
  roundId: string;
  /** null for a combo position. */
  indexId: string | null;
  side: Side;
  amount: bigint;
  /** null until the round starts. */
  matched: bigint | null;
  claimed: boolean;
  /** Matched payout plus unmatched refund; null until settled. */
  payout: bigint | null;
};
/** One trader of the combo universe (GET /universe). */
export type UniverseTrader = {
  slot: number;
  pubkey: string;
  authority: string | null;
  /** Signed USD at 1e6; null when the trader was not in the active set at the last step. */
  equity: bigint | null;
  weightsBps: Weights;
  /** Sum of |weights| in bps (crates/api routes.rs). */
  netExposureBps: number;
};
/** One combo round (GET /combos). `name` is set for the keeper's presets. */
export type ComboSummary = {
  round: string;
  members: number[];
  name: string | null;
  startTs: number;
  endTs: number;
  status: RoundStatus;
  backTotal: bigint;
  fadeTotal: bigint;
  matchedTotal: bigint;
  /** One side was empty at start, or the round expired: full refunds. */
  refundOnly: boolean;
  /** Last step of the off-chain replay; null before the first step. */
  liveTs: number | null;
  /** Return at liveTs, 1e9 (off-chain replay, display only); null before the first step. */
  liveReturn: bigint | null;
  /** Settled return at 1e9; null until settled. */
  finalReturn: bigint | null;
};
export type Stats = { wallets: number; deposits: number; volume: bigint; settledRounds: number };

// ---------- strict decoders ----------

type Obj = Record<string, unknown>;

class DecodeError extends Error {}

function obj(v: unknown, at: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) {
    throw new DecodeError(`${at}: expected an object`);
  }
  return v as Obj;
}
function arr(v: unknown, at: string): unknown[] {
  if (!Array.isArray(v)) throw new DecodeError(`${at}: expected an array`);
  return v;
}
function str(v: unknown, at: string): string {
  if (typeof v !== "string") throw new DecodeError(`${at}: expected a string`);
  return v;
}
/** id-like fields may come as a JSON number or string; keep them as strings. */
function idStr(v: unknown, at: string): string {
  if (typeof v === "string") return v;
  if (typeof v === "number" && Number.isSafeInteger(v)) return String(v);
  throw new DecodeError(`${at}: expected a string or integer id`);
}
function int(v: unknown, at: string): number {
  if (typeof v === "number" && Number.isSafeInteger(v)) return v;
  if (typeof v === "string" && /^-?\d+$/.test(v)) {
    const n = Number(v);
    if (Number.isSafeInteger(n)) return n;
  }
  throw new DecodeError(`${at}: expected a safe integer`);
}
/** Base-unit amounts are strings in the contract; a safe-integer JSON number is also accepted. */
function big(v: unknown, at: string): bigint {
  if (typeof v === "string" && /^-?\d+$/.test(v)) return BigInt(v);
  if (typeof v === "number" && Number.isSafeInteger(v)) return BigInt(v);
  throw new DecodeError(`${at}: expected an integer string`);
}
function bool(v: unknown, at: string): boolean {
  if (typeof v !== "boolean") throw new DecodeError(`${at}: expected a boolean`);
  return v;
}
function nullable<T>(v: unknown, at: string, f: (v: unknown, at: string) => T): T | null {
  return v === null || v === undefined ? null : f(v, at);
}
function weights(v: unknown, at: string): Weights {
  const a = arr(v, at);
  if (a.length !== 3) throw new DecodeError(`${at}: expected 3 weights [sol, btc, eth], got ${a.length}`);
  return [int(a[0], `${at}[0]`), int(a[1], `${at}[1]`), int(a[2], `${at}[2]`)];
}
function status(v: unknown, at: string): RoundStatus {
  const s = str(v, at).toLowerCase();
  if (s === "open" || s === "live" || s === "settled") return s;
  throw new DecodeError(`${at}: unknown round status "${s}"`);
}
function side(v: unknown, at: string): Side {
  const s = str(v, at).toLowerCase();
  if (s === "back" || s === "fade") return s;
  throw new DecodeError(`${at}: unknown side "${s}"`);
}

const decodeIndex = (v: unknown, at: string): IndexSummary => {
  const o = obj(v, at);
  return {
    id: idStr(o.id, `${at}.id`),
    name: str(o.name, `${at}.name`),
    members: arr(o.members, `${at}.members`).map((m, i) => str(m, `${at}.members[${i}]`)),
    value: big(o.value, `${at}.value`),
    change24hBps: nullable(o.change_24h_bps, `${at}.change_24h_bps`, int),
  };
};
const decodePoint = (v: unknown, at: string): IndexPoint => {
  const o = obj(v, at);
  return { ts: int(o.ts, `${at}.ts`), value: big(o.value, `${at}.value`) };
};
const decodeRound = (v: unknown, at: string): Round => {
  const o = obj(v, at);
  return {
    roundId: idStr(o.round_id, `${at}.round_id`),
    startTs: int(o.start_ts, `${at}.start_ts`),
    endTs: int(o.end_ts, `${at}.end_ts`),
    status: status(o.status, `${at}.status`),
    backTotal: big(o.back_total, `${at}.back_total`),
    fadeTotal: big(o.fade_total, `${at}.fade_total`),
    matchedTotal: big(o.matched_total, `${at}.matched_total`),
    startValue: nullable(o.start_value, `${at}.start_value`, big),
    finalReturn: nullable(o.final_return, `${at}.final_return`, big),
  };
};
const decodeTrader = (v: unknown, at: string): Trader => {
  const o = obj(v, at);
  return {
    pubkey: str(o.pubkey, `${at}.pubkey`),
    authority: nullable(o.authority, `${at}.authority`, str),
    equity: big(o.equity, `${at}.equity`),
    positions: arr(o.positions, `${at}.positions`).map((p, i) => {
      const q = obj(p, `${at}.positions[${i}]`);
      return {
        asset: str(q.asset, `${at}.positions[${i}].asset`),
        baseSize: big(q.base_size, `${at}.positions[${i}].base_size`),
        notional: big(q.notional, `${at}.positions[${i}].notional`),
      };
    }),
    weightsBps: weights(o.weights_bps, `${at}.weights_bps`),
  };
};
const decodeTraderPoint = (v: unknown, at: string): TraderPoint => {
  const o = obj(v, at);
  return {
    ts: int(o.ts, `${at}.ts`),
    equity: big(o.equity, `${at}.equity`),
    weightsBps: weights(o.weights_bps, `${at}.weights_bps`),
  };
};
function positionKind(v: unknown, at: string): PositionKind | undefined {
  if (v === undefined) return undefined;
  const s = str(v, at);
  if (s === "index" || s === "combo") return s;
  throw new DecodeError(`${at}: unknown position kind "${s}"`);
}
const decodeUserPosition = (v: unknown, at: string): UserPosition => {
  const o = obj(v, at);
  const kind = positionKind(o.kind, `${at}.kind`);
  return {
    kind,
    ...(kind === undefined ? {} : { round: kind === "combo" ? str(o.round, `${at}.round`) : nullable(o.round, `${at}.round`, str) }),
    roundId: idStr(o.round_id, `${at}.round_id`),
    indexId: kind === "combo" ? nullable(o.index_id, `${at}.index_id`, idStr) : idStr(o.index_id, `${at}.index_id`),
    side: side(o.side, `${at}.side`),
    amount: big(o.amount, `${at}.amount`),
    matched: nullable(o.matched, `${at}.matched`, big),
    claimed: bool(o.claimed, `${at}.claimed`),
    payout: nullable(o.payout, `${at}.payout`, big),
  };
};
function universeSlot(v: unknown, at: string): number {
  const n = int(v, at);
  if (n < 0 || n > 19) throw new DecodeError(`${at}: expected a universe slot 0..19, got ${n}`);
  return n;
}
const decodeUniverseTrader = (v: unknown, at: string): UniverseTrader => {
  const o = obj(v, at);
  return {
    slot: universeSlot(o.slot, `${at}.slot`),
    pubkey: str(o.pubkey, `${at}.pubkey`),
    authority: nullable(o.authority, `${at}.authority`, str),
    equity: nullable(o.equity, `${at}.equity`, big),
    weightsBps: weights(o.weights_bps, `${at}.weights_bps`),
    netExposureBps: int(o.net_exposure_bps, `${at}.net_exposure_bps`),
  };
};
const decodeCombo = (v: unknown, at: string): ComboSummary => {
  const o = obj(v, at);
  return {
    round: str(o.round, `${at}.round`),
    members: arr(o.members, `${at}.members`).map((m, i) => universeSlot(m, `${at}.members[${i}]`)),
    name: nullable(o.name, `${at}.name`, str),
    startTs: int(o.start_ts, `${at}.start_ts`),
    endTs: int(o.end_ts, `${at}.end_ts`),
    status: status(o.status, `${at}.status`),
    backTotal: big(o.back_total, `${at}.back_total`),
    fadeTotal: big(o.fade_total, `${at}.fade_total`),
    matchedTotal: big(o.matched_total, `${at}.matched_total`),
    refundOnly: bool(o.refund_only, `${at}.refund_only`),
    liveTs: nullable(o.live_ts, `${at}.live_ts`, int),
    liveReturn: nullable(o.live_return, `${at}.live_return`, big),
    finalReturn: nullable(o.final_return, `${at}.final_return`, big),
  };
};
const decodeStats = (v: unknown, at: string): Stats => {
  const o = obj(v, at);
  return {
    wallets: int(o.wallets, `${at}.wallets`),
    deposits: int(o.deposits, `${at}.deposits`),
    volume: big(o.volume, `${at}.volume`),
    settledRounds: int(o.settled_rounds, `${at}.settled_rounds`),
  };
};
const list =
  <T,>(f: (v: unknown, at: string) => T) =>
  (v: unknown, at: string): T[] =>
    arr(v, at).map((x, i) => f(x, `${at}[${i}]`));

// ---------- fetch ----------

async function getJson<T>(
  path: string,
  decode: (v: unknown, at: string) => T,
  signal?: AbortSignal,
): Promise<T> {
  const url = `${API_URL}${path}`;
  let res: Response;
  try {
    res = await fetch(url, { signal, cache: "no-store" });
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    throw new Error(`GET ${url} failed: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (!res.ok) {
    const body = await res.text().catch(() => "");
    throw new Error(`GET ${url} returned HTTP ${res.status}${body ? `: ${body.slice(0, 200)}` : ""}`);
  }
  let json: unknown;
  try {
    json = await res.json();
  } catch (e) {
    throw new Error(`GET ${url}: body is not JSON (${e instanceof Error ? e.message : String(e)})`);
  }
  try {
    return decode(json, path);
  } catch (e) {
    if (e instanceof DecodeError) throw new Error(`GET ${url}: unexpected response shape at ${e.message}`);
    throw e;
  }
}

const enc = encodeURIComponent;

export const api = {
  indexes: (s?: AbortSignal) => getJson("/indexes", list(decodeIndex), s),
  indexHistory: (id: string, from: number, to: number, s?: AbortSignal) =>
    getJson(`/indexes/${enc(id)}/history?from=${from}&to=${to}`, list(decodePoint), s),
  rounds: (id: string, s?: AbortSignal) => getJson(`/indexes/${enc(id)}/rounds`, list(decodeRound), s),
  trader: (pubkey: string, s?: AbortSignal) => getJson(`/traders/${enc(pubkey)}`, decodeTrader, s),
  traderHistory: (pubkey: string, from: number, to: number, s?: AbortSignal) =>
    getJson(`/traders/${enc(pubkey)}/history?from=${from}&to=${to}`, list(decodeTraderPoint), s),
  positions: (owner: string, s?: AbortSignal) =>
    getJson(`/positions/${enc(owner)}`, list(decodeUserPosition), s),
  stats: (s?: AbortSignal) => getJson("/stats", decodeStats, s),
  universe: (s?: AbortSignal) => getJson("/universe", list(decodeUniverseTrader), s),
  combos: (st: RoundStatus, s?: AbortSignal) => getJson(`/combos?status=${st}`, list(decodeCombo), s),
  combo: (round: string, s?: AbortSignal) => getJson(`/combos/${enc(round)}`, decodeCombo, s),
  comboHistory: (round: string, s?: AbortSignal) => getJson(`/combos/${enc(round)}/history`, list(decodePoint), s),
};
