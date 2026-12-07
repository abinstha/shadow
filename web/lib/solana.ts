// Pure Solana helpers for the Shadow program: PDAs, the associated token account,
// explorer links. No network calls. Seeds match programs/shadow/src/constants.rs.

import { Buffer } from "buffer";
import { PublicKey, SystemProgram, TransactionInstruction } from "@solana/web3.js";
import type { Side } from "./shadowMath";

export const TOKEN_PROGRAM_ID = new PublicKey("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
export const ASSOCIATED_TOKEN_PROGRAM_ID = new PublicKey("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");

/** Genesis hash of Solana devnet (RPC getGenesisHash). */
export const DEVNET_GENESIS_HASH = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";

const U64_MAX = 18_446_744_073_709_551_615n;
const I64_MIN = -9_223_372_036_854_775_808n;
const I64_MAX = 9_223_372_036_854_775_807n;

const text = (s: string) => new TextEncoder().encode(s);

function u64le(v: bigint): Uint8Array {
  if (v < 0n || v > U64_MAX) throw new Error(`u64 out of range: ${v}`);
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, v, true);
  return out;
}

function i64le(v: bigint): Uint8Array {
  if (v < I64_MIN || v > I64_MAX) throw new Error(`i64 out of range: ${v}`);
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigInt64(0, v, true);
  return out;
}

/** Side seed byte: Back = 0, Fade = 1 (state.rs `Side::seed`). */
export function sideSeed(side: Side): number {
  return side === "back" ? 0 : 1;
}

export const configPda = (program: PublicKey) => PublicKey.findProgramAddressSync([text("config")], program)[0];
export const mintPda = (program: PublicKey) => PublicKey.findProgramAddressSync([text("usdc_mint")], program)[0];
export const vaultPda = (program: PublicKey) => PublicKey.findProgramAddressSync([text("vault")], program)[0];

/** Index PDA: ["index", id as u64 LE]. */
export function indexPda(program: PublicKey, id: bigint): PublicKey {
  return PublicKey.findProgramAddressSync([text("index"), u64le(id)], program)[0];
}

/** Round PDA: ["round", index, start_ts as i64 LE]. */
export function roundPda(program: PublicKey, index: PublicKey, startTs: number): PublicKey {
  if (!Number.isSafeInteger(startTs)) throw new Error(`round start_ts is not an integer: ${startTs}`);
  return PublicKey.findProgramAddressSync([text("round"), index.toBytes(), i64le(BigInt(startTs))], program)[0];
}

/** Position PDA: ["position", round, owner, [side]]. One position per wallet, side and round. */
export function positionPda(program: PublicKey, round: PublicKey, owner: PublicKey, side: Side): PublicKey {
  return PublicKey.findProgramAddressSync(
    [text("position"), round.toBytes(), owner.toBytes(), Uint8Array.of(sideSeed(side))],
    program,
  )[0];
}

/** Feed PDA: ["feed"]. One shared feed serves every combo. */
export const feedPda = (program: PublicKey) => PublicKey.findProgramAddressSync([text("feed")], program)[0];

/**
 * Combo round PDA: ["combo", members (members_len bytes, strictly increasing), start_ts as i64 LE].
 * The same members and start give the same round.
 */
export function comboRoundPda(program: PublicKey, members: number[], startTs: number): PublicKey {
  if (!Number.isSafeInteger(startTs)) throw new Error(`combo start_ts is not an integer: ${startTs}`);
  for (let i = 0; i < members.length; i++) {
    const m = members[i];
    if (!Number.isInteger(m) || m < 0 || m > 255) throw new Error(`combo member ${m} is not a universe slot`);
    if (i > 0 && m <= members[i - 1]) throw new Error("combo members must be strictly increasing (sort them first)");
  }
  return PublicKey.findProgramAddressSync([text("combo"), Uint8Array.from(members), i64le(BigInt(startTs))], program)[0];
}

/** Combo position PDA: ["combo_position", round, owner, [side]]. */
export function comboPositionPda(program: PublicKey, round: PublicKey, owner: PublicKey, side: Side): PublicKey {
  return PublicKey.findProgramAddressSync(
    [text("combo_position"), round.toBytes(), owner.toBytes(), Uint8Array.of(sideSeed(side))],
    program,
  )[0];
}

/** The owner's associated token account for `mint` (SPL Token program). */
export function associatedTokenAddress(owner: PublicKey, mint: PublicKey): PublicKey {
  return PublicKey.findProgramAddressSync(
    [owner.toBytes(), TOKEN_PROGRAM_ID.toBytes(), mint.toBytes()],
    ASSOCIATED_TOKEN_PROGRAM_ID,
  )[0];
}

/**
 * Associated Token Account program `CreateIdempotent` (instruction 1): creates the
 * account if it is missing and does nothing if it exists with the same owner and mint.
 */
export function createAtaIdempotentIx(payer: PublicKey, owner: PublicKey, mint: PublicKey): TransactionInstruction {
  return new TransactionInstruction({
    programId: ASSOCIATED_TOKEN_PROGRAM_ID,
    keys: [
      { pubkey: payer, isSigner: true, isWritable: true },
      { pubkey: associatedTokenAddress(owner, mint), isSigner: false, isWritable: true },
      { pubkey: owner, isSigner: false, isWritable: false },
      { pubkey: mint, isSigner: false, isWritable: false },
      { pubkey: SystemProgram.programId, isSigner: false, isWritable: false },
      { pubkey: TOKEN_PROGRAM_ID, isSigner: false, isWritable: false },
    ],
    data: Buffer.from([1]),
  });
}

function parseU64(text: string, what: string): bigint {
  if (!/^\d{1,20}$/.test(text)) throw new Error(`${what}: "${text}" is not a decimal u64.`);
  const v = BigInt(text);
  if (v > U64_MAX) throw new Error(`${what}: "${text}" is larger than a u64.`);
  return v;
}

/**
 * Parses NEXT_PUBLIC_INDEX_CHAIN_IDS: "apiId=chainId" pairs, comma separated
 * (for example "top10-phoenix=1"). An empty string gives an empty map.
 * A malformed entry or a duplicate API id throws.
 */
export function parseIndexChainIds(raw: string): Map<string, bigint> {
  const out = new Map<string, bigint>();
  for (const part of raw.split(",").map((p) => p.trim()).filter((p) => p !== "")) {
    const m = /^([^=\s]+)=(\S+)$/.exec(part);
    if (!m) throw new Error(`NEXT_PUBLIC_INDEX_CHAIN_IDS: entry "${part}" is not apiId=chainId.`);
    if (out.has(m[1])) throw new Error(`NEXT_PUBLIC_INDEX_CHAIN_IDS: API id "${m[1]}" appears twice.`);
    out.set(m[1], parseU64(m[2], `NEXT_PUBLIC_INDEX_CHAIN_IDS entry "${part}"`));
  }
  return out;
}

/**
 * The on-chain index id (u64) for an API index id: from the configured map, or the
 * API id itself when it is a decimal u64 ("1"). Any other id has no on-chain index
 * and cannot take deposits.
 */
export function onChainIndexId(apiId: string, map: Map<string, bigint>): bigint {
  const mapped = map.get(apiId);
  if (mapped !== undefined) return mapped;
  if (!/^\d+$/.test(apiId)) {
    throw new Error(
      `Index "${apiId}" has no on-chain id. Add "${apiId}=<id>" to NEXT_PUBLIC_INDEX_CHAIN_IDS, or use a decimal API id.`,
    );
  }
  return parseU64(apiId, `Index "${apiId}"`);
}

/**
 * The API index id for a route id: the route id itself when the API has it, else the
 * API id mapped to that on-chain id (so /index/1 opens "top10-phoenix"). null if none.
 */
export function apiIdForRoute(routeId: string, apiIds: string[], map: Map<string, bigint>): string | null {
  if (apiIds.includes(routeId)) return routeId;
  if (!/^\d{1,20}$/.test(routeId)) return null;
  const chainId = BigInt(routeId);
  for (const [apiId, id] of map) if (id === chainId && apiIds.includes(apiId)) return apiId;
  return null;
}

export function explorerTxUrl(signature: string): string {
  return `https://explorer.solana.com/tx/${encodeURIComponent(signature)}?cluster=devnet`;
}

export function explorerAddressUrl(address: string): string {
  return `https://explorer.solana.com/address/${encodeURIComponent(address)}?cluster=devnet`;
}
