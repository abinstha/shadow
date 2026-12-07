// Round 3 open combos: pure rules, Feed decoding, PDAs, instruction encoding and
// pre-send checks of lib/program.ts. No network: the RPC URL is never contacted.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AnchorProvider, BN, Program } from "@anchor-lang/core";
import { Connection, PublicKey } from "@solana/web3.js";
import idl from "../lib/idl/shadow.json";
import {
  COMBO_DURATIONS,
  FEED_ACCOUNT_LEN,
  checkComboDuration,
  checkComboStart,
  decodeFeed,
  directionOf,
  normalizeMembers,
  pickPresetRounds,
  startOptions,
} from "../lib/combo";
import {
  COMBO_POSITION_OWNER_OFFSET,
  COMBO_POSITION_ROUND_OFFSET,
  buildComboInstructions,
  claimCombo,
  depositCombo,
  openOrJoinCombo,
  toChainComboRound,
  toChainPosition,
} from "../lib/program";
import { SHADOW_ERROR_TEXT } from "../lib/programErrors";
import { comboPositionPda, comboRoundPda, configPda, feedPda, mintPda, vaultPda } from "../lib/solana";

const PROGRAM = "7FKuKJfqQEKLg4zGBaj2XL4nfA62Y8pMfsTgZJjLHvuq";
const pid = new PublicKey(PROGRAM);
const USER = new PublicKey("7UiB7CGWmivtjkns8TAwWnTZiERLbGNxBeCkBDdqtbKt");
const offline = new Connection("http://127.0.0.1:1");
const wallet = {
  publicKey: USER,
  signTransaction: () => Promise.reject(new Error("no signing in unit tests")),
  signAllTransactions: () => Promise.reject(new Error("no signing in unit tests")),
};

afterEach(() => vi.unstubAllEnvs());

describe("combo rules (PLAN Round 3, programs/shadow/src/combo.rs)", () => {
  it("members: sorted, 5..=10, distinct, below universe_len", () => {
    expect(normalizeMembers([4, 0, 2, 1, 3], 20)).toEqual([0, 1, 2, 3, 4]);
    expect(normalizeMembers([19, 18, 17, 16, 15, 14, 13, 12, 11, 10], 20)).toHaveLength(10);
    expect(() => normalizeMembers([0, 1, 2, 3], 20)).toThrow(/at least 5 traders/);
    expect(() => normalizeMembers([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 20)).toThrow(/at most 10 traders/);
    expect(() => normalizeMembers([0, 1, 2, 3, 3], 20)).toThrow(/twice/);
    expect(() => normalizeMembers([0, 1, 2, 3, 20], 20)).toThrow(/slot 20 is not in the universe/);
    expect(() => normalizeMembers([0, 1, 2, 3, 1.5], 20)).toThrow(/not a universe slot/);
  });

  it("start options: the next 3 steps at or after now + 60 s", () => {
    expect(startOptions(1_000)).toEqual([1_080, 1_140, 1_200]);
    expect(startOptions(1_020)).toEqual([1_080, 1_140, 1_200]);
    expect(startOptions(1_021)).toEqual([1_140, 1_200, 1_260]);
    for (const s of startOptions(1_796_500_123)) {
      expect(s % 60).toBe(0);
      expect(() => checkComboStart(s, 1_796_500_123)).not.toThrow();
    }
  });

  it("start must be step-aligned, in the future and at most 1 h ahead", () => {
    expect(() => checkComboStart(1_090, 1_000)).toThrow(/60-second step/);
    expect(() => checkComboStart(960, 1_000)).toThrow(/in the future/);
    expect(() => checkComboStart(1_020 + 3_600, 1_000)).toThrow(/at most 1 hour ahead/);
    expect(() => checkComboStart(960 + 3_600, 1_000)).not.toThrow();
  });

  it("duration: whole minutes in [5, 20] min; the UI offers 5, 10 and 20", () => {
    expect(COMBO_DURATIONS).toEqual([300, 600, 1_200]);
    for (const d of COMBO_DURATIONS) expect(() => checkComboDuration(d)).not.toThrow();
    expect(() => checkComboDuration(240)).toThrow(/5 to 20 minutes/);
    expect(() => checkComboDuration(1_260)).toThrow(/5 to 20 minutes/);
    expect(() => checkComboDuration(330)).toThrow(/whole minutes/);
  });

  it("preset cards: next open round with a future start, live round ending first", () => {
    const c = (name: string | null, startTs: number, endTs: number) => ({ name, startTs, endTs });
    const open = [c("Top 5", 900, 1_200), c("Top 5", 1_200, 1_500), c("Top 5", 1_080, 1_380), c(null, 1_020, 1_320)];
    const live = [c("Top 5", 600, 1_000), c("Top 5", 300, 960), c("Biggest longs", 600, 900)];
    const out = pickPresetRounds(open, live, 1_000);
    expect(out.map((p) => p.name)).toEqual(["Top 10", "Top 5", "Biggest longs", "Biggest shorts"]);
    expect(out[0]).toEqual({ name: "Top 10", next: null, live: null });
    expect(out[1].next).toEqual(c("Top 5", 1_080, 1_380));
    expect(out[1].live).toEqual(c("Top 5", 300, 960));
    expect(out[2].live).toEqual(c("Biggest longs", 600, 900));
  });

  it("direction of a weight in bps", () => {
    expect(directionOf(1)).toBe("long");
    expect(directionOf(-1)).toBe("short");
    expect(directionOf(0)).toBe("flat");
  });
});

describe("Feed account decoding (zero-copy, 9,416 bytes)", () => {
  type IdlAcc = { name: string; discriminator: number[] };
  const disc = (idl.accounts as IdlAcc[]).find((a) => a.name === "Feed")!.discriminator;

  function feedBytes(universeLen: number): Uint8Array {
    const b = new Uint8Array(FEED_ACCOUNT_LEN);
    b.set(disc, 0);
    for (let i = 0; i < universeLen; i++) b.set(new PublicKey(i + 1).toBytes(), 8 + 32 * i);
    const v = new DataView(b.buffer);
    v.setBigUint64(8 + 640, BigInt(universeLen), true);
    v.setBigUint64(8 + 648, 3n, true); // universe_epoch
    v.setBigInt64(8 + 656, 1_796_500_020n, true); // last_ts
    v.setBigInt64(8 + 664, 1_796_500_001n, true);
    v.setBigInt64(8 + 672, 1_796_500_002n, true);
    v.setBigInt64(8 + 680, 1_796_500_003n, true);
    v.setBigUint64(8 + 688, 2n, true); // active_rounds
    return b;
  }

  it("reads the header fields at their repr(C) offsets", () => {
    const f = decodeFeed(feedBytes(20));
    expect(f.universeLen).toBe(20);
    expect(f.universe).toHaveLength(20);
    expect(f.universe[0].equals(new PublicKey(1))).toBe(true);
    expect(f.universe[19].equals(new PublicKey(20))).toBe(true);
    expect(f.universeEpoch).toBe(3n);
    expect(f.lastTs).toBe(1_796_500_020);
    expect(f.lastPublishTimes).toEqual([1_796_500_001, 1_796_500_002, 1_796_500_003]);
    expect(f.activeRounds).toBe(2n);
  });

  it("rejects a wrong discriminator, a wrong length and universe_len > 20", () => {
    const b = feedBytes(20);
    b[0] ^= 1;
    expect(() => decodeFeed(b)).toThrow(/not a Feed account/);
    expect(() => decodeFeed(feedBytes(20).subarray(0, 9_000))).toThrow(/9000 bytes, expected 9416/);
    const bad = feedBytes(20);
    new DataView(bad.buffer).setBigUint64(8 + 640, 21n, true);
    expect(() => decodeFeed(bad)).toThrow(/universe_len 21/);
  });
});

describe("combo PDAs", () => {
  it("the Feed PDA equals the devnet Feed account", () => {
    expect(feedPda(pid).toBase58()).toBe("J2qupHiWHNoBET2WpMSXwSuprgwJ1Sv4JNPU9TB8m5Rt");
  });

  it("round and Fade position equal the accounts created on devnet (open+deposit 4A6cHkgq…)", () => {
    const round = comboRoundPda(pid, [2, 5, 8, 11, 14], 1_796_555_340);
    expect(round.toBase58()).toBe("2h8g8bHURnuExrAaCXNL3R6DatcLDFTLtkpCghatwDox");
    expect(comboPositionPda(pid, round, USER, "fade").toBase58()).toBe("Cvpii5nfwokoWb89D49jT1eMAwdNAaNagD2mc6NpoK1t");
  });

  it("round seeds use members_len bytes, not a padded 10-byte array", () => {
    const r = comboRoundPda(pid, [0, 1, 2, 3, 4], 1_800_000_000);
    const padded = PublicKey.findProgramAddressSync(
      [new TextEncoder().encode("combo"), Uint8Array.from([0, 1, 2, 3, 4, 0, 0, 0, 0, 0]), new Uint8Array(8)],
      pid,
    )[0];
    expect(r.equals(padded)).toBe(false);
    expect(r.equals(comboRoundPda(pid, [0, 1, 2, 3, 5], 1_800_000_000))).toBe(false);
    expect(r.equals(comboRoundPda(pid, [0, 1, 2, 3, 4], 1_800_000_060))).toBe(false);
    expect(() => comboRoundPda(pid, [4, 3, 2, 1, 0], 1_800_000_000)).toThrow(/strictly increasing/);
  });

  it("position seeds differ per side and from index positions", () => {
    const r = comboRoundPda(pid, [0, 1, 2, 3, 4], 1_800_000_000);
    expect(comboPositionPda(pid, r, USER, "back").equals(comboPositionPda(pid, r, USER, "fade"))).toBe(false);
  });
});

describe("combo instruction encoding follows the IDL", () => {
  beforeEach(() => vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", PROGRAM));
  type IdlIx = { name: string; discriminator: number[]; accounts: { name: string; writable?: boolean; signer?: boolean }[] };
  const ixDef = (name: string) => (idl.instructions as IdlIx[]).find((i) => i.name === name)!;
  const le = (n: bigint, bytes: number) => {
    const b = new Uint8Array(8);
    new DataView(b.buffer).setBigInt64(0, n, true);
    return [...b.subarray(0, bytes)];
  };

  it("open_combo_round, deposit_combo and claim_combo: data, account order and flags", async () => {
    const members = [1, 3, 5, 7, 9];
    const startTs = 1_800_000_000;
    const { openIx, depositIx, claimIx, round } = await buildComboInstructions(offline, USER, members, startTs, 600);
    expect(round.equals(comboRoundPda(pid, members, startTs))).toBe(true);
    // bytes = u32 length + bytes; then i64 start_ts, u32 duration_secs.
    expect([...openIx.data]).toEqual([
      ...ixDef("open_combo_round").discriminator,
      ...le(5n, 4),
      ...members,
      ...le(BigInt(startTs), 8),
      ...le(600n, 4),
    ]);
    // Side::Fade is variant 1; amount u64.
    expect([...depositIx.data]).toEqual([...ixDef("deposit_combo").discriminator, 1, ...le(7n, 8)]);
    expect([...claimIx.data]).toEqual([...ixDef("claim_combo").discriminator]);
    for (const [ix, name] of [
      [openIx, "open_combo_round"],
      [depositIx, "deposit_combo"],
      [claimIx, "claim_combo"],
    ] as const) {
      const def = ixDef(name);
      expect(ix.programId.toBase58()).toBe(PROGRAM);
      expect(ix.keys.map((k) => [k.isWritable, k.isSigner])).toEqual(
        def.accounts.map((a) => [a.writable === true, a.signer === true]),
      );
    }
    expect(openIx.keys.map((k) => k.pubkey.toBase58())).toEqual(
      [USER, configPda(pid), feedPda(pid), round, new PublicKey("11111111111111111111111111111111")].map((k) => k.toBase58()),
    );
    expect(depositIx.keys[2].pubkey.equals(round)).toBe(true);
    expect(depositIx.keys[3].pubkey.equals(comboPositionPda(pid, round, USER, "fade"))).toBe(true);
    expect(depositIx.keys[4].pubkey.equals(mintPda(pid))).toBe(true);
    expect(depositIx.keys[6].pubkey.equals(vaultPda(pid))).toBe(true);
  });
});

describe("combo account decoding", () => {
  const coder = new Program(idl as never, new AnchorProvider(offline, wallet, {})).coder.accounts;
  it("ComboRound and ComboPosition round-trip; memcmp offsets owner 8, round 40", async () => {
    const buf = await coder.encode("comboRound", {
      members: [0, 2, 4, 6, 8, 0, 0, 0, 0, 0],
      membersLen: 5,
      universeEpoch: new BN(1),
      opener: USER,
      startTs: new BN(1_800_000_000),
      endTs: new BN(1_800_000_600),
      endValue: new BN("1010000000"),
      backTotal: new BN(25),
      fadeTotal: new BN(10),
      matchedTotal: new BN(10),
      finalReturn: new BN("10000000"),
      status: { settled: {} },
      refundOnly: false,
      paidOut: new BN(0),
      positions: 2,
      bump: 255,
    });
    const r = toChainComboRound(USER, coder.decode("comboRound", buf));
    expect(r).toMatchObject({
      members: [0, 2, 4, 6, 8],
      universeEpoch: 1n,
      startTs: 1_800_000_000,
      endTs: 1_800_000_600,
      endValue: 1_010_000_000n,
      finalReturn: 10_000_000n,
      status: "settled",
      positions: 2,
    });
    expect(r.opener.equals(USER)).toBe(true);

    const round = comboRoundPda(pid, [0, 2, 4, 6, 8], 1_800_000_000);
    const pbuf = await coder.encode("comboPosition", {
      owner: USER,
      round,
      side: { back: {} },
      amount: new BN(9),
      offset: new BN(1),
      claimed: true,
      bump: 1,
    });
    const o = COMBO_POSITION_OWNER_OFFSET;
    const ro = COMBO_POSITION_ROUND_OFFSET;
    expect(new PublicKey(pbuf.subarray(o, o + 32)).equals(USER)).toBe(true);
    expect(new PublicKey(pbuf.subarray(ro, ro + 32)).equals(round)).toBe(true);
    expect(toChainPosition(USER, coder.decode("comboPosition", pbuf))).toMatchObject({
      side: "back",
      amount: 9n,
      offset: 1n,
      claimed: true,
    });
  });

  it("rejects members_len outside 5..=10", async () => {
    const raw = {
      members: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
      membersLen: 11,
      universeEpoch: new BN(1),
      opener: USER,
      startTs: new BN(0),
      endTs: new BN(0),
      endValue: new BN(0),
      backTotal: new BN(0),
      fadeTotal: new BN(0),
      matchedTotal: new BN(0),
      finalReturn: new BN(0),
      status: { open: {} },
      refundOnly: false,
      paidOut: new BN(0),
      positions: 0,
      bump: 1,
    };
    const buf = await coder.encode("comboRound", raw);
    expect(() => toChainComboRound(USER, coder.decode("comboRound", buf))).toThrow(/members_len 11/);
  });
});

describe("combo writes check inputs before any network call", () => {
  beforeEach(() => vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", PROGRAM));
  const ctx = { connection: offline, wallet };
  const now = 1_800_000_000;

  it("openOrJoinCombo: members, duration, start and amount", async () => {
    const base = { members: [0, 1, 2, 3, 4], startTs: now + 120, durationSecs: 300, side: "fade" as const, amount: 20_000_000n };
    await expect(openOrJoinCombo(ctx, { ...base, members: [0, 1, 2, 3] }, now)).rejects.toThrow(
      /Open combo failed: pick at least 5 traders/,
    );
    await expect(openOrJoinCombo(ctx, { ...base, durationSecs: 1_500 }, now)).rejects.toThrow(/5 to 20 minutes/);
    await expect(openOrJoinCombo(ctx, { ...base, startTs: now + 90 }, now)).rejects.toThrow(/60-second step/);
    await expect(openOrJoinCombo(ctx, { ...base, startTs: now }, now)).rejects.toThrow(/in the future/);
    await expect(openOrJoinCombo(ctx, { ...base, amount: 0n }, now)).rejects.toThrow(/above zero/);
  });

  it("depositCombo and claimCombo say what failed when the RPC is down", async () => {
    const round = comboRoundPda(pid, [0, 1, 2, 3, 4], now + 120);
    await expect(depositCombo(ctx, { round, side: "back", amount: 1n }, now)).rejects.toThrow(/^Deposit failed: /);
    await expect(claimCombo(ctx, { round, side: "back" })).rejects.toThrow(/^Claim failed: /);
  });
});

describe("combo program errors have readable text", () => {
  it("6031..6038", () => {
    for (let c = 6031; c <= 6038; c++) expect(SHADOW_ERROR_TEXT[c]?.text.length ?? 0).toBeGreaterThan(10);
    expect(SHADOW_ERROR_TEXT[6033].text).toMatch(/5 to 10/);
  });
});
