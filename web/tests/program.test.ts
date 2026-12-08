import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AnchorError, AnchorProvider, BN, Program } from "@anchor-lang/core";
import { Connection, PublicKey } from "@solana/web3.js";
import idl from "../lib/idl/shadow.json";
import {
  POSITION_OWNER_OFFSET,
  POSITION_ROUND_OFFSET,
  buildClaimTxs,
  buildUserInstructions,
  claim,
  deposit,
  faucet,
  programId,
  summarizeBook,
  toChainPosition,
  toChainRound,
  type ChainPosition,
} from "../lib/program";
import { SHADOW_ERROR_TEXT, describeError } from "../lib/programErrors";
import {
  associatedTokenAddress,
  configPda,
  explorerTxUrl,
  indexPda,
  mintPda,
  apiIdForRoute,
  onChainIndexId,
  parseIndexChainIds,
  positionPda,
  roundPda,
  vaultPda,
} from "../lib/solana";
import { claimAmount } from "../lib/shadowMath";

const PROGRAM = "AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS";
const USER = new PublicKey("7UiB7CGWmivtjkns8TAwWnTZiERLbGNxBeCkBDdqtbKt");
const HOUSE = new PublicKey("ETyWzYg23KNmbnadT2aiVckYsxWKhK5VCZPh89jMKMpq");
// Never contacted: instruction building and account coding need no network.
const offline = new Connection("http://127.0.0.1:1");
const wallet = {
  publicKey: USER,
  signTransaction: () => Promise.reject(new Error("no signing in unit tests")),
  signAllTransactions: () => Promise.reject(new Error("no signing in unit tests")),
};

afterEach(() => vi.unstubAllEnvs());

describe("program id", () => {
  it('throws "program not deployed yet" when NEXT_PUBLIC_PROGRAM_ID is unset', async () => {
    vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", "");
    const ctx = { connection: offline, wallet };
    await expect(faucet(ctx)).rejects.toThrow("program not deployed yet");
    await expect(deposit(ctx, { indexId: 1n, startTs: 60, side: "back", amount: 1n })).rejects.toThrow(
      "program not deployed yet",
    );
    await expect(claim(ctx, { round: USER, side: "back" })).rejects.toThrow("program not deployed yet");
  });

  it("rejects an invalid program id", () => {
    vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", "not-a-key");
    expect(() => programId()).toThrow(/not a valid public key/);
  });

  it("rejects an id that differs from the IDL address", () => {
    vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", "11111111111111111111111111111111");
    expect(() => programId()).toThrow(/does not match the IDL address AHKS/);
  });

  it("accepts the devnet id, which equals the IDL address", () => {
    vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", PROGRAM);
    expect(programId().toBase58()).toBe(PROGRAM);
    expect(idl.address).toBe(PROGRAM);
  });
});

describe("PDAs match the devnet accounts created by init_config and faucet", () => {
  const pid = new PublicKey(PROGRAM);
  it("config, mint and vault", () => {
    expect(configPda(pid).toBase58()).toBe("3AouJXiiYYQCkaAi4qVnBV7oi9HTovyGu67TSzFgrEVi");
    expect(mintPda(pid).toBase58()).toBe("12z29etHUW2K4evw8GtGB3Br352qQRF48SR33xzKLs7Q");
    expect(vaultPda(pid).toBase58()).toBe("8QfJEVypiLjqfiv4wfvnCZC5cmtoweoKCybxH3NnKQ51");
  });
  it("associated token accounts of the user and house wallets", () => {
    const mint = mintPda(pid);
    expect(associatedTokenAddress(USER, mint).toBase58()).toBe("Tk9BKHrUC6n4sDU1WyR2tQjzfQw7vnLdizsCTVaPxnb");
    expect(associatedTokenAddress(HOUSE, mint).toBase58()).toBe("DccJAY9PJ2gr9s5Zxj4THDsJYckBUyvFft5aNybhM92k");
  });
  it("index 1, its 5-minute round and a Fade position created on devnet (deposit 2tRL7y4Y…)", () => {
    const index1 = indexPda(pid, 1n);
    expect(index1.toBase58()).toBe("BJWBhGp9beijLqnsh8QSggqhGSp6joY9AVzzh8jgpW5w");
    const round = roundPda(pid, index1, 1_796_487_000);
    expect(round.toBase58()).toBe("AVDBsbKdT4ShXpFKJN3ovy7458NmGH6b7D49wBf6nipx");
    const owner = new PublicKey("6UthGoGK6oRU8VFyCWyfrbVbwmgfo9tvn1ULV3pCFJsn");
    expect(positionPda(pid, round, owner, "fade").toBase58()).toBe("FbEQnYuk7ppWuUbQZXKnzzaZu1KVHrFT444zs2ogG1PQ");
  });
  it("index, round and position seeds are distinct per input", () => {
    const i1 = indexPda(pid, 1n);
    expect(i1.equals(indexPda(pid, 2n))).toBe(false);
    const r = roundPda(pid, i1, 1_800_000_000);
    expect(r.equals(roundPda(pid, i1, 1_800_000_060))).toBe(false);
    expect(positionPda(pid, r, USER, "back").equals(positionPda(pid, r, USER, "fade"))).toBe(false);
  });
  it("on-chain index id: configured map first, then a decimal API id", () => {
    const map = parseIndexChainIds("top10-phoenix=1, other=7");
    expect(onChainIndexId("top10-phoenix", map)).toBe(1n);
    expect(onChainIndexId("42", map)).toBe(42n);
    expect(() => onChainIndexId("top10-size", map)).toThrow(/has no on-chain id/);
    expect(() => onChainIndexId("99999999999999999999", map)).toThrow(/larger than a u64/);
    expect(parseIndexChainIds("").size).toBe(0);
    expect(() => parseIndexChainIds("top10-phoenix")).toThrow(/not apiId=chainId/);
    expect(() => parseIndexChainIds("a=1,a=2")).toThrow(/appears twice/);
    expect(() => parseIndexChainIds("a=-1")).toThrow(/not a decimal u64/);
  });
  it("route id resolves to an API id, also through the on-chain id", () => {
    const map = parseIndexChainIds("top10-phoenix=1");
    const ids = ["top10-phoenix", "top10-size"];
    expect(apiIdForRoute("top10-size", ids, map)).toBe("top10-size");
    expect(apiIdForRoute("1", ids, map)).toBe("top10-phoenix");
    expect(apiIdForRoute("2", ids, map)).toBeNull();
    expect(apiIdForRoute("1", ["top10-size"], map)).toBeNull();
  });
  it("explorer link points at devnet", () => {
    expect(explorerTxUrl("abc")).toBe("https://explorer.solana.com/tx/abc?cluster=devnet");
  });
});

describe("instruction encoding follows the IDL", () => {
  beforeEach(() => vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", PROGRAM));

  type IdlIx = { name: string; discriminator: number[]; accounts: { name: string; writable?: boolean; signer?: boolean }[] };
  const ixDef = (name: string) => (idl.instructions as IdlIx[]).find((i) => i.name === name)!;
  const u64 = (n: number) => {
    const b = new Uint8Array(8);
    new DataView(b.buffer).setBigUint64(0, BigInt(n), true);
    return [...b];
  };

  it("faucet, deposit and claim: discriminator, args, account order and flags", async () => {
    const pid = new PublicKey(PROGRAM);
    const round = roundPda(pid, indexPda(pid, 1n), 1_800_000_000);
    const { faucetIx, depositIx, claimIx } = await buildUserInstructions(offline, USER, round);

    expect([...faucetIx.data]).toEqual([...ixDef("faucet").discriminator, ...u64(5)]);
    // Side::Fade is variant 1.
    expect([...depositIx.data]).toEqual([...ixDef("deposit").discriminator, 1, ...u64(7)]);
    expect([...claimIx.data]).toEqual([...ixDef("claim").discriminator]);

    for (const [ix, name] of [
      [faucetIx, "faucet"],
      [depositIx, "deposit"],
      [claimIx, "claim"],
    ] as const) {
      const def = ixDef(name);
      expect(ix.programId.toBase58()).toBe(PROGRAM);
      expect(ix.keys.map((k) => [k.isWritable, k.isSigner])).toEqual(
        def.accounts.map((a) => [a.writable === true, a.signer === true]),
      );
    }
    expect(depositIx.keys[2].pubkey.equals(round)).toBe(true);
    expect(depositIx.keys[3].pubkey.equals(positionPda(pid, round, USER, "fade"))).toBe(true);
    expect(depositIx.keys[6].pubkey.toBase58()).toBe("8QfJEVypiLjqfiv4wfvnCZC5cmtoweoKCybxH3NnKQ51");
  });
});

describe("account decoding", () => {
  // The same camelCase coder the client uses (Program converts the IDL).
  const coder = new Program(idl as never, new AnchorProvider(offline, wallet, {})).coder.accounts;
  it("Round and Position round-trip through the IDL coder", async () => {
    const index = new PublicKey(PROGRAM);
    const raw = {
      index,
      startTs: new BN(1_800_000_000),
      endTs: new BN(1_800_000_300),
      startValue: new BN("1000000000"),
      endValue: new BN("1010000000"),
      backTotal: new BN("25000000"),
      fadeTotal: new BN("10000000"),
      matchedTotal: new BN("10000000"),
      finalReturn: new BN("-10000000"),
      status: { settled: {} },
      refundOnly: false,
      paidOut: new BN(0),
      positions: 3,
      bump: 254,
    };
    const buf = await coder.encode("round", raw);
    const r = toChainRound(index, coder.decode("round", buf));
    expect(r).toMatchObject({
      startTs: 1_800_000_000,
      endTs: 1_800_000_300,
      backTotal: 25_000_000n,
      finalReturn: -10_000_000n,
      status: "settled",
      positions: 3,
    });

    const pbuf = await coder.encode("position", {
      owner: USER,
      round: index,
      side: { fade: {} },
      amount: new BN(7),
      offset: new BN(3),
      claimed: false,
      bump: 1,
    });
    // The memcmp offsets in lib/program.ts: owner at 8, round at 40.
    const oOff = POSITION_OWNER_OFFSET;
    const rOff = POSITION_ROUND_OFFSET;
    expect(new PublicKey(pbuf.subarray(oOff, oOff + 32)).equals(USER)).toBe(true);
    expect(new PublicKey(pbuf.subarray(rOff, rOff + 32)).equals(index)).toBe(true);
    const p = toChainPosition(USER, coder.decode("position", pbuf));
    expect(p).toMatchObject({ side: "fade", amount: 7n, offset: 3n, claimed: false });
  });

  it("counts sides and sums house deposits", () => {
    const pos = (owner: PublicKey, side: "back" | "fade", amount: bigint, offset: bigint): ChainPosition => ({
      address: owner,
      owner,
      round: owner,
      side,
      amount,
      offset,
      claimed: false,
    });
    // Back 10; Fade: house 25 first (offset 0), then the user 1 (offset 25). matched_total = 10.
    const book = summarizeBook([pos(USER, "back", 10n, 0n), pos(HOUSE, "fade", 25n, 0n), pos(USER, "fade", 1n, 25n)], HOUSE, 10n);
    expect(book).toEqual({
      backCount: 1,
      fadeCount: 2,
      houseBack: { deposited: 0n, matched: 0n },
      houseFade: { deposited: 25n, matched: 10n },
    });
    expect(summarizeBook([], null, 0n)).toEqual({ backCount: 0, fadeCount: 0, houseBack: null, houseFade: null });
  });
});

describe("claim amount mirrors rules::claim_amount", () => {
  it("refund-only returns the deposit", () => {
    expect(claimAmount({ refundOnly: true, matchedTotal: 0n, finalReturn: 0n }, { side: "back", amount: 9n, offset: 0n })).toBe(9n);
  });
  it("matched payout plus unmatched refund", () => {
    // matched = min(10 - 4, 8) = 6, refund 2; r = -2% -> Fade gets 6 * 1.10 = 6.6 -> 6 (floor) in base units of 1e6 scale
    const round = { refundOnly: false, matchedTotal: 10_000_000n, finalReturn: -20_000_000n };
    expect(claimAmount(round, { side: "fade", amount: 8_000_000n, offset: 4_000_000n })).toBe(6_600_000n + 2_000_000n);
    expect(claimAmount(round, { side: "back", amount: 8_000_000n, offset: 4_000_000n })).toBe(5_400_000n + 2_000_000n);
  });
});

describe("readable program errors", () => {
  it("has text for every error in the IDL, with the same name", () => {
    for (const e of idl.errors) {
      expect(SHADOW_ERROR_TEXT[e.code]?.name, `code ${e.code}`).toBe(e.name);
    }
    expect(Object.keys(SHADOW_ERROR_TEXT).length).toBe(idl.errors.length);
  });

  it("maps an AnchorError parsed from program logs", () => {
    const logs = [
      `Program ${PROGRAM} invoke [1]`,
      "Program log: Instruction: Deposit",
      "Program log: AnchorError thrown in programs/shadow/src/lib.rs:90. Error Code: DepositClosed. Error Number: 6017. Error Message: deposits close at start_ts.",
      `Program ${PROGRAM} consumed 5000 of 200000 compute units`,
      `Program ${PROGRAM} failed: custom program error: 0x1781`,
    ];
    const err = AnchorError.parse(logs);
    expect(err).not.toBeNull();
    expect(describeError(err)).toBe(
      "Deposits for this round closed at its start time. Wait for the next round. [DepositClosed 6017]",
    );
  });

  it("maps log patterns and wallet errors", () => {
    expect(describeError({ message: "x", logs: ["Allocate: account Address { address: Abc } already in use"] })).toMatch(
      /already have a position on this side/,
    );
    expect(
      describeError({ message: "x", logs: ["Program log: Error: insufficient funds", "Program TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA failed: custom program error: 0x1"] }),
    ).toMatch(/Not enough test USDC/);
    expect(describeError({ message: "Attempt to debit an account but found no record of a prior credit." })).toMatch(
      /no devnet SOL/,
    );
    expect(
      describeError({ message: "Simulation failed. Message: Transaction simulation failed: Blockhash not found. Logs: []." }),
    ).toMatch(/expired while it waited for your wallet, so nothing was sent/);
    const rejected = Object.assign(new Error("User rejected the request."), { name: "WalletSignTransactionError" });
    expect(describeError(rejected)).toBe("You rejected the transaction in your wallet.");
    expect(describeError(new Error("something new"))).toBe("something new");
  });
});

describe("claim all", () => {
  beforeEach(() => vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", idl.address));

  it("packs 6 claims per transaction and every transaction fits the 1232-byte limit", async () => {
    const items = Array.from({ length: 13 }, (_, i) => ({ combo: i % 2 === 0, round: PublicKey.unique(), side: (i % 3 ? "back" : "fade") as "back" | "fade" }));
    const txs = await buildClaimTxs({ connection: offline, wallet }, items);
    expect(txs.map((t) => t.instructions.length)).toEqual([7, 7, 2]); // ATA create + claims
    for (const tx of txs) {
      tx.feePayer = USER;
      tx.recentBlockhash = PublicKey.default.toBase58();
      expect(tx.serializeMessage().length + 1 + 64).toBeLessThanOrEqual(1232); // + one signature
    }
  });
});
