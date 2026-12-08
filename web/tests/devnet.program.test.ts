// Live devnet test of lib/program.ts with a real signer. Skipped unless
// SHADOW_DEVNET_KEYPAIR is set. It spends devnet SOL (one faucet fee, plus a deposit
// or claim when asked). The keypair is read from its path and never printed.
//
//   SHADOW_DEVNET_KEYPAIR=~/.config/solana/shadow-devnet-user.json pnpm vitest run tests/devnet.program.test.ts
// Optional, to also deposit into an existing open round:
//   SHADOW_DEVNET_INDEX=1 SHADOW_DEVNET_ROUND_START=<start_ts> SHADOW_DEVNET_SIDE=back SHADOW_DEVNET_AMOUNT=1000000
// Optional, to claim a settled position:
//   SHADOW_DEVNET_CLAIM_ROUND=<round pubkey> SHADOW_DEVNET_CLAIM_SIDE=back
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { Connection, Keypair, PublicKey, type Transaction, type VersionedTransaction } from "@solana/web3.js";
import {
  claim,
  deposit,
  faucet,
  fetchOwnerPositions,
  fetchRound,
  roundAddress,
  usdcBalance,
  type Ctx,
} from "../lib/program";
import { explorerTxUrl } from "../lib/solana";

const keypairPath = process.env.SHADOW_DEVNET_KEYPAIR;
const RPC = process.env.SHADOW_DEVNET_RPC ?? "https://api.devnet.solana.com";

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

describe.runIf(keypairPath)("devnet program client (real signatures)", () => {
  let ctx: Ctx;

  beforeAll(() => {
    vi.stubEnv("NEXT_PUBLIC_PROGRAM_ID", "AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS");
    ctx = { connection: new Connection(RPC, "confirmed"), wallet: keypairWallet(loadKeypair(keypairPath ?? "")) };
    console.log(`wallet ${ctx.wallet.publicKey.toBase58()} on ${RPC}`);
  });

  it("faucet mints exactly 1 test USDC and returns a confirmed signature", async () => {
    const before = (await usdcBalance(ctx.connection, ctx.wallet.publicKey)) ?? 0n;
    const sig = await faucet(ctx, 1_000_000n);
    console.log(`faucet signature ${sig}\n  ${explorerTxUrl(sig)}`);
    const status = await ctx.connection.getSignatureStatus(sig, { searchTransactionHistory: true });
    expect(status.value?.err ?? null).toBeNull();
    const after = await usdcBalance(ctx.connection, ctx.wallet.publicKey);
    console.log(`test USDC balance ${before} -> ${after} (base units)`);
    expect(after).toBe(before + 1_000_000n);
  }, 90_000);

  it("faucet over the limit fails with the readable program error (preflight, no fee)", async () => {
    await expect(faucet(ctx, 1_001_000_000n)).rejects.toThrow(
      "Faucet failed: The faucet gives 1 to 1,000 test USDC per request. [FaucetAmount 6003]",
    );
  }, 60_000);

  it("deposit into a round that does not exist fails before signing", async () => {
    await expect(
      deposit(ctx, { indexId: 999_999n, startTs: 1_800_000_000, side: "back", amount: 1_000_000n }),
    ).rejects.toThrow(/does not exist on devnet/);
  }, 60_000);

  const depIndex = process.env.SHADOW_DEVNET_INDEX;
  const depStart = process.env.SHADOW_DEVNET_ROUND_START;
  it.runIf(depIndex && depStart)("deposit into an open round", async () => {
    const indexId = BigInt(depIndex ?? "");
    const startTs = Number(depStart);
    const side = process.env.SHADOW_DEVNET_SIDE === "fade" ? "fade" : "back";
    const amount = BigInt(process.env.SHADOW_DEVNET_AMOUNT ?? "1000000");
    const sig = await deposit(ctx, { indexId, startTs, side, amount });
    console.log(`deposit signature ${sig}\n  ${explorerTxUrl(sig)}`);
    const r = await fetchRound(ctx.connection, roundAddress(indexId, startTs));
    console.log(`round back_total=${r?.backTotal} fade_total=${r?.fadeTotal} positions=${r?.positions}`);
    const mine = await fetchOwnerPositions(ctx.connection, ctx.wallet.publicKey);
    expect(mine.some((p) => p.round.equals(roundAddress(indexId, startTs)) && p.side === side)).toBe(true);
  }, 90_000);

  const claimRound = process.env.SHADOW_DEVNET_CLAIM_ROUND;
  it.runIf(claimRound)("claim a settled position", async () => {
    const side = process.env.SHADOW_DEVNET_CLAIM_SIDE === "fade" ? "fade" : "back";
    const before = (await usdcBalance(ctx.connection, ctx.wallet.publicKey)) ?? 0n;
    const sig = await claim(ctx, { round: new PublicKey(claimRound ?? ""), side });
    console.log(`claim signature ${sig}\n  ${explorerTxUrl(sig)}`);
    const after = await usdcBalance(ctx.connection, ctx.wallet.publicKey);
    console.log(`test USDC balance ${before} -> ${after} (base units)`);
  }, 90_000);
});
