// Live devnet run of the combo client path in lib/program.ts with a real signer.
// Skipped unless SHADOW_DEVNET_KEYPAIR and SHADOW_DEVNET_OPEN_COMBO=1 are set.
// It opens a user combo round of 5 members and deposits Fade 20 test USDC in ONE
// transaction (open_combo_round + deposit_combo). The round then counts in the Feed's
// active_rounds until it settles or expires. The keypair is read by path, never printed.
//
//   SHADOW_DEVNET_KEYPAIR=~/.config/solana/shadow-devnet-user.json SHADOW_DEVNET_OPEN_COMBO=1 \
//     pnpm vitest run tests/devnet.combo.test.ts --silent=false
// Optional: SHADOW_DEVNET_COMBO_MEMBERS=2,5,8,11,14  SHADOW_DEVNET_COMBO_LEAD_SECS=1800
//           SHADOW_DEVNET_COMBO_DURATION=300
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { Connection, Keypair, type Transaction, type VersionedTransaction } from "@solana/web3.js";
import { STEP_SECS } from "../lib/combo";
import {
  fetchComboRound,
  fetchComboRoundPositions,
  fetchFeed,
  openOrJoinCombo,
  usdcBalance,
  type Ctx,
} from "../lib/program";
import { explorerAddressUrl, explorerTxUrl } from "../lib/solana";

const keypairPath = process.env.SHADOW_DEVNET_KEYPAIR;
const enabled = keypairPath !== undefined && process.env.SHADOW_DEVNET_OPEN_COMBO === "1";
const RPC = process.env.SHADOW_DEVNET_RPC ?? "https://api.devnet.solana.com";
const MEMBERS = (process.env.SHADOW_DEVNET_COMBO_MEMBERS ?? "2,5,8,11,14").split(",").map((x) => Number(x.trim()));
const LEAD_SECS = Number(process.env.SHADOW_DEVNET_COMBO_LEAD_SECS ?? "1800");
const DURATION = Number(process.env.SHADOW_DEVNET_COMBO_DURATION ?? "300");
const FADE_AMOUNT = 20_000_000n; // 20 test USDC

function loadKeypair(path: string): Keypair {
  const p = path.startsWith("~/") ? `${homedir()}${path.slice(1)}` : path;
  const bytes = JSON.parse(readFileSync(p, "utf8")) as number[];
  return Keypair.fromSecretKey(Uint8Array.from(bytes));
}

function keypairWallet(kp: Keypair) {
  const sign = <T extends Transaction | VersionedTransaction>(tx: T): T => {
    if ("version" in tx) tx.sign([kp]);
    else tx.partialSign(kp);
    return tx;
  };
  return {
    publicKey: kp.publicKey,
    signTransaction: async <T extends Transaction | VersionedTransaction>(tx: T) => sign(tx),
    signAllTransactions: async <T extends Transaction | VersionedTransaction>(txs: T[]) => txs.map(sign),
  };
}

describe.runIf(enabled)("devnet combo client (real signatures)", () => {
  let ctx: Ctx;

  beforeAll(() => {
    vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", "AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS");
    ctx = { connection: new Connection(RPC, "confirmed"), wallet: keypairWallet(loadKeypair(keypairPath ?? "")) };
    console.log(`wallet ${ctx.wallet.publicKey.toBase58()} on ${RPC}`);
  });

  it("reads the Feed header", async () => {
    const feed = await fetchFeed(ctx.connection);
    expect(feed).not.toBeNull();
    console.log(
      `feed universe_len=${feed?.universeLen} epoch=${feed?.universeEpoch} last_ts=${feed?.lastTs} active_rounds=${feed?.activeRounds} slot0=${feed?.universe[0].toBase58()}`,
    );
    expect(feed?.universeLen).toBeGreaterThanOrEqual(5);
  }, 60_000);

  it("refuses 4 members before signing", async () => {
    const now = Math.floor(Date.now() / 1000);
    const startTs = Math.ceil((now + LEAD_SECS) / STEP_SECS) * STEP_SECS;
    await expect(
      openOrJoinCombo(ctx, { members: MEMBERS.slice(0, 4), startTs, durationSecs: DURATION, side: "fade", amount: 1n }, now),
    ).rejects.toThrow(/Open combo failed: pick at least 5 traders/);
  }, 60_000);

  it("opens a 5-member combo round and deposits Fade 20 test USDC in one transaction", async () => {
    const now = Math.floor(Date.now() / 1000);
    const startTs = Math.ceil((now + LEAD_SECS) / STEP_SECS) * STEP_SECS;
    const before = (await usdcBalance(ctx.connection, ctx.wallet.publicKey)) ?? 0n;
    const feedBefore = await fetchFeed(ctx.connection);
    const res = await openOrJoinCombo(ctx, {
      members: MEMBERS,
      startTs,
      durationSecs: DURATION,
      side: "fade",
      amount: FADE_AMOUNT,
    });
    console.log(`open+deposit signature ${res.signature}\n  ${explorerTxUrl(res.signature)}`);
    console.log(`round ${res.round.toBase58()} opened=${res.opened} start_ts=${startTs} end_ts=${startTs + DURATION}`);
    console.log(`  ${explorerAddressUrl(res.round.toBase58())}\n  share link: /combo/${res.round.toBase58()}`);
    expect(res.opened).toBe(true);
    const status = await ctx.connection.getSignatureStatus(res.signature, { searchTransactionHistory: true });
    expect(status.value?.err ?? null).toBeNull();

    const r = await fetchComboRound(ctx.connection, res.round);
    console.log(
      `round on chain: members=[${r?.members.join(",")}] epoch=${r?.universeEpoch} status=${r?.status} back_total=${r?.backTotal} fade_total=${r?.fadeTotal} positions=${r?.positions} opener=${r?.opener.toBase58()}`,
    );
    expect(r?.members).toEqual([...MEMBERS].sort((a, b) => a - b));
    expect(r?.status).toBe("open");
    expect(r?.startTs).toBe(startTs);
    expect(r?.endTs).toBe(startTs + DURATION);
    expect(r?.fadeTotal).toBe(FADE_AMOUNT);
    expect(r?.opener.equals(ctx.wallet.publicKey)).toBe(true);

    const positions = await fetchComboRoundPositions(ctx.connection, res.round);
    const mine = positions.find((p) => p.owner.equals(ctx.wallet.publicKey) && p.side === "fade");
    console.log(`position ${mine?.address.toBase58()} side=${mine?.side} amount=${mine?.amount} offset=${mine?.offset}`);
    expect(mine?.amount).toBe(FADE_AMOUNT);

    const after = await usdcBalance(ctx.connection, ctx.wallet.publicKey);
    console.log(`test USDC balance ${before} -> ${after} (base units)`);
    expect(after).toBe(before - FADE_AMOUNT);
    const feedAfter = await fetchFeed(ctx.connection);
    console.log(`feed active_rounds ${feedBefore?.activeRounds} -> ${feedAfter?.activeRounds}`);
    expect(feedAfter?.activeRounds).toBe((feedBefore?.activeRounds ?? 0n) + 1n);

    // A second Fade deposit by the same wallet is refused before signing.
    await expect(
      openOrJoinCombo(ctx, { members: MEMBERS, startTs, durationSecs: DURATION, side: "fade", amount: 1n }),
    ).rejects.toThrow(/already have a Fade position in this combo round/);
  }, 120_000);
});
