// Client for the Shadow on-chain program (devnet), built on @anchor-lang/core 1.2.2
// and the IDL copied from target/idl/shadow.json (see lib/idl/).
// Writes: faucet, deposit, claim; combos: open + deposit, deposit, claim.
// Reads: rounds, positions, test USDC balance; combos: Feed, combo rounds and positions.
// Every write returns the confirmed transaction signature or throws a readable error.
// Nothing here returns a fake success.

import { AnchorProvider, BN, Program } from "@anchor-lang/core";
import {
  Connection,
  PublicKey,
  SystemProgram,
  Transaction,
  type VersionedTransaction,
} from "@solana/web3.js";
import idlJson from "./idl/shadow.json";
import type { Shadow } from "./idl/shadow";
import { formatUsdc } from "./format";
import { describeError } from "./programErrors";
import { claimAmount, matchedAmount, type Side } from "./shadowMath";
import { Buffer } from "buffer";
import {
  UNIVERSE_MAX,
  checkComboDuration,
  checkComboStart,
  decodeFeed,
  normalizeMembers,
  type ChainFeed,
} from "./combo";
import {
  TOKEN_PROGRAM_ID,
  associatedTokenAddress,
  comboPositionPda,
  comboRoundPda,
  configPda,
  createAtaIdempotentIx,
  feedPda,
  indexPda,
  mintPda,
  positionPda,
  roundPda,
  vaultPda,
} from "./solana";

export class ProgramNotDeployedError extends Error {
  constructor() {
    super("program not deployed yet");
    this.name = "ProgramNotDeployedError";
  }
}

/** The configured program id. It must equal the address in the copied IDL. */
export function programId(): PublicKey {
  // Must be a literal process.env.NEXT_PUBLIC_* access so Next.js inlines it.
  const raw = process.env.NEXT_PUBLIC_PROGRAM_ID;
  if (raw === undefined || raw.trim() === "") throw new ProgramNotDeployedError();
  let id: PublicKey;
  try {
    id = new PublicKey(raw.trim());
  } catch (e) {
    throw new Error(
      `NEXT_PUBLIC_PROGRAM_ID is not a valid public key ("${raw}"): ${e instanceof Error ? e.message : String(e)}`,
    );
  }
  if (id.toBase58() !== idlJson.address) {
    throw new Error(
      `NEXT_PUBLIC_PROGRAM_ID ${id.toBase58()} does not match the IDL address ${idlJson.address} (lib/idl/shadow.json). Copy the IDL of the deployed program.`,
    );
  }
  return id;
}

/** Most test USDC one faucet call mints (FAUCET_MAX in constants.rs): 1,000 USDC. */
export const FAUCET_MAX = 1_000_000_000n;

/** Anything that can sign: the wallet adapter's AnchorWallet, or a Keypair wrapper in tests. */
export type WalletSigner = {
  publicKey: PublicKey;
  signTransaction<T extends Transaction | VersionedTransaction>(tx: T): Promise<T>;
  signAllTransactions<T extends Transaction | VersionedTransaction>(txs: T[]): Promise<T[]>;
};

export type Ctx = { connection: Connection; wallet: WalletSigner };

const readOnlyWallet = (): WalletSigner => ({
  publicKey: PublicKey.default,
  signTransaction: () => Promise.reject(new Error("Connect a wallet first.")),
  signAllTransactions: () => Promise.reject(new Error("Connect a wallet first.")),
});

function shadowProgram(connection: Connection, wallet: WalletSigner = readOnlyWallet()): Program<Shadow> {
  programId(); // checks env and IDL address first
  const provider = new AnchorProvider(connection, wallet, { commitment: "confirmed", preflightCommitment: "confirmed" });
  return new Program<Shadow>(idlJson as unknown as Shadow, provider);
}

/** Runs a send and turns any failure into one readable error. */
async function send(what: string, f: () => Promise<string>): Promise<string> {
  try {
    return await f();
  } catch (e) {
    throw new Error(`${what} failed: ${describeError(e)}`, { cause: e });
  }
}

// ---------------------------------------------------------------- reads

export type ChainRoundStatus = "open" | "live" | "settled";

export type ChainRound = {
  address: PublicKey;
  index: PublicKey;
  startTs: number;
  endTs: number;
  startValue: bigint;
  endValue: bigint;
  backTotal: bigint;
  fadeTotal: bigint;
  matchedTotal: bigint;
  finalReturn: bigint;
  status: ChainRoundStatus;
  refundOnly: boolean;
  paidOut: bigint;
  positions: number;
};

export type ChainPosition = {
  address: PublicKey;
  owner: PublicKey;
  round: PublicKey;
  side: Side;
  amount: bigint;
  offset: bigint;
  claimed: boolean;
};

type BNLike = { toString(): string };
const big = (v: BNLike): bigint => BigInt(v.toString());
function num(v: BNLike, field: string): number {
  const n = Number(v.toString());
  if (!Number.isSafeInteger(n)) throw new Error(`${field} is not a safe integer: ${v.toString()}`);
  return n;
}
function enumKey<K extends string>(v: object, keys: readonly K[], field: string): K {
  const k = Object.keys(v)[0];
  if (k === undefined || !(keys as readonly string[]).includes(k)) throw new Error(`${field}: unknown variant ${JSON.stringify(v)}`);
  return k as K;
}

/** Converts an Anchor-decoded Round account. Exported for tests. */
export function toChainRound(address: PublicKey, a: {
  index: PublicKey;
  startTs: BNLike;
  endTs: BNLike;
  startValue: BNLike;
  endValue: BNLike;
  backTotal: BNLike;
  fadeTotal: BNLike;
  matchedTotal: BNLike;
  finalReturn: BNLike;
  status: object;
  refundOnly: boolean;
  paidOut: BNLike;
  positions: number;
}): ChainRound {
  return {
    address,
    index: a.index,
    startTs: num(a.startTs, "round.start_ts"),
    endTs: num(a.endTs, "round.end_ts"),
    startValue: big(a.startValue),
    endValue: big(a.endValue),
    backTotal: big(a.backTotal),
    fadeTotal: big(a.fadeTotal),
    matchedTotal: big(a.matchedTotal),
    finalReturn: big(a.finalReturn),
    status: enumKey(a.status, ["open", "live", "settled"] as const, "round.status"),
    refundOnly: a.refundOnly,
    paidOut: big(a.paidOut),
    positions: a.positions,
  };
}

/** Converts an Anchor-decoded Position account. Exported for tests. */
export function toChainPosition(address: PublicKey, a: {
  owner: PublicKey;
  round: PublicKey;
  side: object;
  amount: BNLike;
  offset: BNLike;
  claimed: boolean;
}): ChainPosition {
  return {
    address,
    owner: a.owner,
    round: a.round,
    side: enumKey(a.side, ["back", "fade"] as const, "position.side"),
    amount: big(a.amount),
    offset: big(a.offset),
    claimed: a.claimed,
  };
}

/** The round PDA for an on-chain index id and a round start time. */
export function roundAddress(indexId: bigint, startTs: number): PublicKey {
  const pid = programId();
  return roundPda(pid, indexPda(pid, indexId), startTs);
}

/** The Round account, or null when it does not exist. */
export async function fetchRound(connection: Connection, address: PublicKey): Promise<ChainRound | null> {
  const a = await shadowProgram(connection).account.round.fetchNullable(address);
  return a === null ? null : toChainRound(address, a);
}

/** Several Round accounts in one RPC call; null for missing ones. */
export async function fetchRounds(connection: Connection, addresses: PublicKey[]): Promise<(ChainRound | null)[]> {
  if (addresses.length === 0) return [];
  const rows = await shadowProgram(connection).account.round.fetchMultiple(addresses);
  return rows.map((a, i) => (a === null ? null : toChainRound(addresses[i], a)));
}

// Position layout: 8 discriminator, owner (32) at 8, round (32) at 40.
export const POSITION_OWNER_OFFSET = 8;
export const POSITION_ROUND_OFFSET = 40;

/** Every position of one round (getProgramAccounts with a memcmp on `round`). */
export async function fetchRoundPositions(connection: Connection, round: PublicKey): Promise<ChainPosition[]> {
  const rows = await shadowProgram(connection).account.position.all([
    { memcmp: { offset: POSITION_ROUND_OFFSET, bytes: round.toBase58() } },
  ]);
  return rows.map((r) => toChainPosition(r.publicKey, r.account));
}

/** Every position of one wallet. */
export async function fetchOwnerPositions(connection: Connection, owner: PublicKey): Promise<ChainPosition[]> {
  const rows = await shadowProgram(connection).account.position.all([
    { memcmp: { offset: POSITION_OWNER_OFFSET, bytes: owner.toBase58() } },
  ]);
  return rows.map((r) => toChainPosition(r.publicKey, r.account));
}

export type HouseSide = { deposited: bigint; matched: bigint };

export type RoundBook = {
  backCount: number;
  fadeCount: number;
  /** House deposits per side and their matched part; null when no house wallet is configured. */
  houseBack: HouseSide | null;
  houseFade: HouseSide | null;
};

/** The matched total of a round: fixed at start, or min(back, fade) if it started now. */
export function roundMatchedTotal(r: {
  status: ChainRoundStatus;
  backTotal: bigint;
  fadeTotal: bigint;
  matchedTotal: bigint;
}): bigint {
  if (r.status !== "open") return r.matchedTotal;
  return r.backTotal < r.fadeTotal ? r.backTotal : r.fadeTotal;
}

/** Counts positions per side and sums the house wallet's deposits and matched stake. */
export function summarizeBook(positions: ChainPosition[], house: PublicKey | null, matchedTotal: bigint): RoundBook {
  let backCount = 0;
  let fadeCount = 0;
  const hb: HouseSide = { deposited: 0n, matched: 0n };
  const hf: HouseSide = { deposited: 0n, matched: 0n };
  for (const p of positions) {
    if (p.side === "back") backCount++;
    else fadeCount++;
    if (house && p.owner.equals(house)) {
      const h = p.side === "back" ? hb : hf;
      h.deposited += p.amount;
      h.matched += matchedAmount(p.offset, p.amount, matchedTotal);
    }
  }
  return { backCount, fadeCount, houseBack: house ? hb : null, houseFade: house ? hf : null };
}

/** Test USDC balance in base units; null when the wallet has no test USDC account yet. */
export async function usdcBalance(connection: Connection, owner: PublicKey): Promise<bigint | null> {
  const ata = associatedTokenAddress(owner, mintPda(programId()));
  const info = await connection.getAccountInfo(ata, "confirmed");
  if (info === null) return null;
  const bal = await connection.getTokenAccountBalance(ata, "confirmed");
  return BigInt(bal.value.amount);
}

/** What a position gets on claim: matched payout plus refund (rules::claim_amount). Index or combo. */
export function positionClaimAmount(
  round: { refundOnly: boolean; matchedTotal: bigint; finalReturn: bigint },
  p: { side: Side; amount: bigint; offset: bigint },
): bigint {
  return claimAmount(
    { refundOnly: round.refundOnly, matchedTotal: round.matchedTotal, finalReturn: round.finalReturn },
    { side: p.side, amount: p.amount, offset: p.offset },
  );
}

// ---------------------------------------------------------------- writes

/** faucet(amount): mints test USDC to the wallet. Creates its token account first if needed. */
export async function faucet(ctx: Ctx, amount: bigint = FAUCET_MAX): Promise<string> {
  const pid = programId();
  const program = shadowProgram(ctx.connection, ctx.wallet);
  const owner = ctx.wallet.publicKey;
  const mint = mintPda(pid);
  return send("Faucet", () =>
    program.methods
      .faucet(new BN(amount.toString()))
      .accountsStrict({
        user: owner,
        config: configPda(pid),
        usdcMint: mint,
        to: associatedTokenAddress(owner, mint),
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .preInstructions([createAtaIdempotentIx(owner, owner, mint)])
      .rpc(),
  );
}

export type DepositArgs = {
  /** On-chain index id (u64). */
  indexId: bigint;
  /** Round start (unix seconds): with the index it gives the round PDA. */
  startTs: number;
  side: Side;
  /** USDC base units (1e6). */
  amount: bigint;
};

/** deposit(side, amount) into an open round. Checks the round and balance first. */
export async function deposit(ctx: Ctx, args: DepositArgs, nowSecs = Math.floor(Date.now() / 1000)): Promise<string> {
  const pid = programId();
  const program = shadowProgram(ctx.connection, ctx.wallet);
  const owner = ctx.wallet.publicKey;
  const round = roundAddress(args.indexId, args.startTs);
  const r = await fetchRound(ctx.connection, round);
  if (r === null) {
    throw new Error(
      `Deposit failed: round ${round.toBase58()} (index ${args.indexId}, start ${args.startTs}) does not exist on devnet.`,
    );
  }
  if (r.status !== "open") throw new Error(`Deposit failed: this round is ${r.status}, not open.`);
  if (nowSecs >= r.startTs) throw new Error("Deposit failed: deposits closed at the round start. Wait for the next round.");
  if (args.amount <= 0n) throw new Error("Deposit failed: enter an amount above zero.");
  const position = positionPda(pid, round, owner, args.side);
  if ((await ctx.connection.getAccountInfo(position, "confirmed")) !== null) {
    throw new Error(
      `Deposit failed: you already have a ${args.side === "back" ? "Back" : "Fade"} position in this round. Each wallet deposits once per side per round.`,
    );
  }
  const balance = await usdcBalance(ctx.connection, owner);
  if (balance === null || balance < args.amount) {
    throw new Error(
      `Deposit failed: you have ${balance === null ? "no test USDC account" : formatUsdc(balance)}; this deposit needs ${formatUsdc(args.amount)}. Use the faucet first.`,
    );
  }
  const mint = mintPda(pid);
  return send("Deposit", () =>
    program.methods
      .deposit(args.side === "back" ? { back: {} } : { fade: {} }, new BN(args.amount.toString()))
      .accountsStrict({
        owner,
        config: configPda(pid),
        round,
        position,
        usdcMint: mint,
        ownerToken: associatedTokenAddress(owner, mint),
        vault: vaultPda(pid),
        tokenProgram: TOKEN_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
      })
      .rpc(),
  );
}

export type ClaimArgs = { round: PublicKey; side: Side };

/** claim(): pays matched payout plus refund of a settled round to the wallet. */
export async function claim(ctx: Ctx, args: ClaimArgs): Promise<string> {
  const pid = programId();
  const program = shadowProgram(ctx.connection, ctx.wallet);
  const owner = ctx.wallet.publicKey;
  const position = positionPda(pid, args.round, owner, args.side);
  const r = await fetchRound(ctx.connection, args.round);
  if (r === null) throw new Error(`Claim failed: round ${args.round.toBase58()} does not exist on devnet.`);
  if (r.status !== "settled") throw new Error(`Claim failed: this round is ${r.status}; claims open after it settles.`);
  const mint = mintPda(pid);
  return send("Claim", () =>
    program.methods
      .claim()
      .accountsStrict({
        owner,
        config: configPda(pid),
        round: args.round,
        position,
        usdcMint: mint,
        ownerToken: associatedTokenAddress(owner, mint),
        vault: vaultPda(pid),
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .preInstructions([createAtaIdempotentIx(owner, owner, mint)])
      .rpc(),
  );
}

/** Builds (does not send) the three user instructions. For tests of account order and data. */
export async function buildUserInstructions(connection: Connection, owner: PublicKey, round: PublicKey) {
  const pid = programId();
  const program = shadowProgram(connection);
  const mint = mintPda(pid);
  const ownerToken = associatedTokenAddress(owner, mint);
  const faucetIx = await program.methods
    .faucet(new BN(5))
    .accountsStrict({ user: owner, config: configPda(pid), usdcMint: mint, to: ownerToken, tokenProgram: TOKEN_PROGRAM_ID })
    .instruction();
  const depositIx = await program.methods
    .deposit({ fade: {} }, new BN(7))
    .accountsStrict({
      owner,
      config: configPda(pid),
      round,
      position: positionPda(pid, round, owner, "fade"),
      usdcMint: mint,
      ownerToken,
      vault: vaultPda(pid),
      tokenProgram: TOKEN_PROGRAM_ID,
      systemProgram: SystemProgram.programId,
    })
    .instruction();
  const claimIx = await program.methods
    .claim()
    .accountsStrict({
      owner,
      config: configPda(pid),
      round,
      position: positionPda(pid, round, owner, "fade"),
      usdcMint: mint,
      ownerToken,
      vault: vaultPda(pid),
      tokenProgram: TOKEN_PROGRAM_ID,
    })
    .instruction();
  return { faucetIx, depositIx, claimIx };
}

// ================================================================ Round 3: open combos

export type ChainComboRound = {
  address: PublicKey;
  /** Universe slots, strictly increasing (members_len of them). */
  members: number[];
  universeEpoch: bigint;
  opener: PublicKey;
  startTs: number;
  endTs: number;
  /** Replayed value at end_ts (1e9); 0 until settled. */
  endValue: bigint;
  backTotal: bigint;
  fadeTotal: bigint;
  matchedTotal: bigint;
  finalReturn: bigint;
  status: ChainRoundStatus;
  refundOnly: boolean;
  paidOut: bigint;
  positions: number;
};

/** Converts an Anchor-decoded ComboRound account. Exported for tests. */
export function toChainComboRound(address: PublicKey, a: {
  members: number[];
  membersLen: number;
  universeEpoch: BNLike;
  opener: PublicKey;
  startTs: BNLike;
  endTs: BNLike;
  endValue: BNLike;
  backTotal: BNLike;
  fadeTotal: BNLike;
  matchedTotal: BNLike;
  finalReturn: BNLike;
  status: object;
  refundOnly: boolean;
  paidOut: BNLike;
  positions: number;
}): ChainComboRound {
  if (a.membersLen < 5 || a.membersLen > 10) {
    throw new Error(`combo round ${address.toBase58()}: members_len ${a.membersLen} is outside 5..=10`);
  }
  return {
    address,
    members: [...a.members].slice(0, a.membersLen),
    universeEpoch: big(a.universeEpoch),
    opener: a.opener,
    startTs: num(a.startTs, "combo.start_ts"),
    endTs: num(a.endTs, "combo.end_ts"),
    endValue: big(a.endValue),
    backTotal: big(a.backTotal),
    fadeTotal: big(a.fadeTotal),
    matchedTotal: big(a.matchedTotal),
    finalReturn: big(a.finalReturn),
    status: enumKey(a.status, ["open", "live", "settled"] as const, "combo.status"),
    refundOnly: a.refundOnly,
    paidOut: big(a.paidOut),
    positions: a.positions,
  };
}

/** The shared Feed header, or null when the Feed account does not exist. */
export async function fetchFeed(connection: Connection): Promise<ChainFeed | null> {
  const info = await connection.getAccountInfo(feedPda(programId()), "confirmed");
  if (info === null) return null;
  if (!info.owner.equals(programId())) throw new Error(`Feed account is owned by ${info.owner.toBase58()}, not the Shadow program.`);
  return decodeFeed(info.data);
}

/** The ComboRound account, or null when it does not exist. */
export async function fetchComboRound(connection: Connection, address: PublicKey): Promise<ChainComboRound | null> {
  const a = await shadowProgram(connection).account.comboRound.fetchNullable(address);
  return a === null ? null : toChainComboRound(address, a);
}

/** Several ComboRound accounts in one RPC call; null for missing ones. */
export async function fetchComboRounds(connection: Connection, addresses: PublicKey[]): Promise<(ChainComboRound | null)[]> {
  if (addresses.length === 0) return [];
  const rows = await shadowProgram(connection).account.comboRound.fetchMultiple(addresses);
  return rows.map((a, i) => (a === null ? null : toChainComboRound(addresses[i], a)));
}

// ComboPosition layout: 8 discriminator, owner (32) at 8, round (32) at 40.
export const COMBO_POSITION_OWNER_OFFSET = 8;
export const COMBO_POSITION_ROUND_OFFSET = 40;

/** Every position of one combo round. */
export async function fetchComboRoundPositions(connection: Connection, round: PublicKey): Promise<ChainPosition[]> {
  const rows = await shadowProgram(connection).account.comboPosition.all([
    { memcmp: { offset: COMBO_POSITION_ROUND_OFFSET, bytes: round.toBase58() } },
  ]);
  return rows.map((r) => toChainPosition(r.publicKey, r.account));
}

/** Every combo position of one wallet. */
export async function fetchOwnerComboPositions(connection: Connection, owner: PublicKey): Promise<ChainPosition[]> {
  const rows = await shadowProgram(connection).account.comboPosition.all([
    { memcmp: { offset: COMBO_POSITION_OWNER_OFFSET, bytes: owner.toBase58() } },
  ]);
  return rows.map((r) => toChainPosition(r.publicKey, r.account));
}

/** The combo round address for sorted members and a start time. */
export function comboRoundAddress(members: number[], startTs: number): PublicKey {
  return comboRoundPda(programId(), members, startTs);
}

/** Runs the whole write (checks and send) and prefixes any failure with `what failed:`. */
async function guarded<T>(what: string, f: () => Promise<T>): Promise<T> {
  try {
    return await f();
  } catch (e) {
    throw new Error(`${what} failed: ${describeError(e)}`, { cause: e });
  }
}

async function checkCanDeposit(ctx: Ctx, round: PublicKey, side: Side, amount: bigint): Promise<PublicKey> {
  const position = comboPositionPda(programId(), round, ctx.wallet.publicKey, side);
  if ((await ctx.connection.getAccountInfo(position, "confirmed")) !== null) {
    throw new Error(
      `You already have a ${side === "back" ? "Back" : "Fade"} position in this combo round. Each wallet deposits once per side per round.`,
    );
  }
  const balance = await usdcBalance(ctx.connection, ctx.wallet.publicKey);
  if (balance === null || balance < amount) {
    throw new Error(
      `You have ${balance === null ? "no test USDC account" : formatUsdc(balance)}; this deposit needs ${formatUsdc(amount)}. Use the faucet first.`,
    );
  }
  return position;
}

function depositComboMethod(program: Program<Shadow>, owner: PublicKey, round: PublicKey, side: Side, amount: bigint) {
  const pid = programId();
  const mint = mintPda(pid);
  return program.methods
    .depositCombo(side === "back" ? { back: {} } : { fade: {} }, new BN(amount.toString()))
    .accountsStrict({
      owner,
      config: configPda(pid),
      round,
      position: comboPositionPda(pid, round, owner, side),
      usdcMint: mint,
      ownerToken: associatedTokenAddress(owner, mint),
      vault: vaultPda(pid),
      tokenProgram: TOKEN_PROGRAM_ID,
      systemProgram: SystemProgram.programId,
    });
}

export type OpenComboArgs = {
  /** Universe slots in any order; they are sorted and checked (5..=10, distinct, in the universe). */
  members: number[];
  /** Step-aligned start, in the future, at most 1 h ahead. */
  startTs: number;
  /** 300..=1200, whole minutes. */
  durationSecs: number;
  side: Side;
  /** USDC base units (1e6). */
  amount: bigint;
};

export type OpenComboResult = {
  signature: string;
  round: PublicKey;
  /** false when the round already existed (same members and start) and this only deposited. */
  opened: boolean;
};

/**
 * Opens a combo round and deposits in one transaction (open_combo_round + deposit_combo).
 * If the same members and start already form an open round, it only deposits.
 * Checks members, times, the Feed, the round, the position and the balance first.
 */
export async function openOrJoinCombo(
  ctx: Ctx,
  args: OpenComboArgs,
  nowSecs = Math.floor(Date.now() / 1000),
): Promise<OpenComboResult> {
  return guarded("Open combo", async () => {
    const pid = programId();
    if (args.amount <= 0n) throw new Error("Enter an amount above zero.");
    checkComboDuration(args.durationSecs);
    checkComboStart(args.startTs, nowSecs);
    // Count and duplicates first (no network); the universe bound after reading the Feed.
    normalizeMembers(args.members, UNIVERSE_MAX);
    const program = shadowProgram(ctx.connection, ctx.wallet);
    const owner = ctx.wallet.publicKey;
    const feed = await fetchFeed(ctx.connection);
    if (feed === null) throw new Error("The combo feed does not exist on devnet yet (the admin must run set-universe).");
    const members = normalizeMembers(args.members, feed.universeLen);
    const round = comboRoundPda(pid, members, args.startTs);
    const existing = await fetchComboRound(ctx.connection, round);
    if (existing !== null) {
      if (existing.status !== "open") throw new Error(`This combo round already exists and is ${existing.status}.`);
      if (existing.endTs - existing.startTs !== args.durationSecs) {
        throw new Error(
          `This combo with this start already exists with a ${(existing.endTs - existing.startTs) / 60}-minute length. Pick that length or another start.`,
        );
      }
    }
    await checkCanDeposit(ctx, round, args.side, args.amount);
    const deposit = depositComboMethod(program, owner, round, args.side, args.amount);
    if (existing !== null) {
      const signature = await deposit.rpc();
      return { signature, round, opened: false };
    }
    const depositIx = await deposit.instruction();
    try {
      // One transaction: open_combo_round, then deposit_combo into the new round.
      const signature = await program.methods
        .openComboRound(Buffer.from(members), new BN(args.startTs), args.durationSecs)
        .accountsStrict({
          payer: owner,
          config: configPda(pid),
          feed: feedPda(pid),
          round,
          systemProgram: SystemProgram.programId,
        })
        .postInstructions([depositIx])
        .rpc();
      return { signature, round, opened: true };
    } catch (e) {
      const logs = (e as { logs?: unknown }).logs;
      if (Array.isArray(logs) && logs.some((l) => typeof l === "string" && l.includes(round.toBase58()) && l.includes("already in use"))) {
        throw new Error("Someone opened this combo round a moment ago. Deposit into it from its page.", { cause: e });
      }
      throw e;
    }
  });
}

export type ComboDepositArgs = { round: PublicKey; side: Side; amount: bigint };

/** deposit_combo(side, amount) into an open combo round before its start. */
export async function depositCombo(
  ctx: Ctx,
  args: ComboDepositArgs,
  nowSecs = Math.floor(Date.now() / 1000),
): Promise<string> {
  return guarded("Deposit", async () => {
    if (args.amount <= 0n) throw new Error("Enter an amount above zero.");
    const program = shadowProgram(ctx.connection, ctx.wallet);
    const r = await fetchComboRound(ctx.connection, args.round);
    if (r === null) throw new Error(`Combo round ${args.round.toBase58()} does not exist on devnet.`);
    if (r.status !== "open") throw new Error(`This combo round is ${r.status}, not open.`);
    if (nowSecs >= r.startTs) throw new Error("Deposits closed at the round start.");
    await checkCanDeposit(ctx, args.round, args.side, args.amount);
    return depositComboMethod(program, ctx.wallet.publicKey, args.round, args.side, args.amount).rpc();
  });
}

/** claim_combo(): pays matched payout plus refund of a settled combo position. */
export async function claimCombo(ctx: Ctx, args: { round: PublicKey; side: Side }): Promise<string> {
  return guarded("Claim", async () => {
    const pid = programId();
    const program = shadowProgram(ctx.connection, ctx.wallet);
    const owner = ctx.wallet.publicKey;
    const r = await fetchComboRound(ctx.connection, args.round);
    if (r === null) throw new Error(`Combo round ${args.round.toBase58()} does not exist on devnet.`);
    if (r.status !== "settled") throw new Error(`This combo round is ${r.status}; claims open after it settles.`);
    const mint = mintPda(pid);
    return program.methods
      .claimCombo()
      .accountsStrict({
        owner,
        config: configPda(pid),
        round: args.round,
        position: comboPositionPda(pid, args.round, owner, args.side),
        usdcMint: mint,
        ownerToken: associatedTokenAddress(owner, mint),
        vault: vaultPda(pid),
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .preInstructions([createAtaIdempotentIx(owner, owner, mint)])
      .rpc();
  });
}

export type ClaimItem = { combo: boolean; round: PublicKey; side: Side };
const CLAIMS_PER_TX = 6;

/** Claim instructions for settled positions, CLAIMS_PER_TX per transaction (unsigned). */
export async function buildClaimTxs(ctx: Ctx, items: ClaimItem[]): Promise<Transaction[]> {
  const pid = programId();
  const program = shadowProgram(ctx.connection, ctx.wallet);
  const owner = ctx.wallet.publicKey;
  const mint = mintPda(pid);
  const accounts = (round: PublicKey, position: PublicKey) => ({
    owner,
    config: configPda(pid),
    round,
    position,
    usdcMint: mint,
    ownerToken: associatedTokenAddress(owner, mint),
    vault: vaultPda(pid),
    tokenProgram: TOKEN_PROGRAM_ID,
  });
  const ixs = await Promise.all(
    items.map((it) =>
      it.combo
        ? program.methods.claimCombo().accountsStrict(accounts(it.round, comboPositionPda(pid, it.round, owner, it.side))).instruction()
        : program.methods.claim().accountsStrict(accounts(it.round, positionPda(pid, it.round, owner, it.side))).instruction(),
    ),
  );
  const txs: Transaction[] = [];
  for (let i = 0; i < ixs.length; i += CLAIMS_PER_TX) {
    txs.push(new Transaction().add(createAtaIdempotentIx(owner, owner, mint), ...ixs.slice(i, i + CLAIMS_PER_TX)));
  }
  return txs;
}

/** Claims every given settled position with one wallet prompt (signAllTransactions); returns the signatures. */
export async function claimMany(ctx: Ctx, items: ClaimItem[]): Promise<string[]> {
  return guarded("Claim", async () => {
    const program = shadowProgram(ctx.connection, ctx.wallet);
    const txs = await buildClaimTxs(ctx, items);
    return (program.provider as AnchorProvider).sendAll(txs.map((tx) => ({ tx })));
  });
}

/** Builds (does not send) open_combo_round, deposit_combo (Fade 7) and claim_combo. For tests. */
export async function buildComboInstructions(
  connection: Connection,
  owner: PublicKey,
  members: number[],
  startTs: number,
  durationSecs: number,
) {
  const pid = programId();
  const program = shadowProgram(connection);
  const round = comboRoundPda(pid, members, startTs);
  const mint = mintPda(pid);
  const openIx = await program.methods
    .openComboRound(Buffer.from(members), new BN(startTs), durationSecs)
    .accountsStrict({ payer: owner, config: configPda(pid), feed: feedPda(pid), round, systemProgram: SystemProgram.programId })
    .instruction();
  const depositIx = await depositComboMethod(program, owner, round, "fade", 7n).instruction();
  const claimIx = await program.methods
    .claimCombo()
    .accountsStrict({
      owner,
      config: configPda(pid),
      round,
      position: comboPositionPda(pid, round, owner, "fade"),
      usdcMint: mint,
      ownerToken: associatedTokenAddress(owner, mint),
      vault: vaultPda(pid),
      tokenProgram: TOKEN_PROGRAM_ID,
    })
    .instruction();
  return { openIx, depositIx, claimIx, round };
}
