"use client";

import { useAnchorWallet, useConnection, useWallet } from "@solana/wallet-adapter-react";
import { PublicKey } from "@solana/web3.js";
import { HOUSE_WALLET } from "./config";
import type { ChainFeed } from "./combo";
import {
  fetchComboRound,
  fetchComboRoundPositions,
  fetchComboRounds,
  fetchFeed,
  fetchOwnerComboPositions,
  fetchOwnerPositions,
  fetchRound,
  fetchRoundPositions,
  fetchRounds,
  roundAddress,
  roundMatchedTotal,
  summarizeBook,
  usdcBalance,
  type ChainComboRound,
  type ChainPosition,
  type ChainRound,
  type Ctx,
  type RoundBook,
} from "./program";
import { useChainVersion } from "./refresh";
import { DEVNET_GENESIS_HASH } from "./solana";
import { usePoll, type PollState } from "./usePoll";

const CHAIN_POLL_MS = 15_000;

/** Connection plus signer of the connected wallet; null when no wallet is connected. */
export function useCtx(): Ctx | null {
  const { connection } = useConnection();
  const wallet = useAnchorWallet();
  return wallet ? { connection, wallet } : null;
}

export function houseWallet(): PublicKey | null {
  if (HOUSE_WALLET === "") return null;
  return new PublicKey(HOUSE_WALLET);
}

export type WalletStatus = {
  /** True when the app's RPC is Solana devnet (genesis hash check). */
  rpcIsDevnet: boolean;
  /** false when the wallet lists its chains and devnet is not one; null when it does not say. */
  walletSupportsDevnet: boolean | null;
  solLamports: number | null;
  /** Test USDC base units; null when the wallet has no test USDC account. */
  usdc: bigint | null;
};

export function useWalletStatus(): PollState<WalletStatus> & { connected: boolean } {
  const { connection } = useConnection();
  const { publicKey, wallet } = useWallet();
  const version = useChainVersion();
  const owner = publicKey?.toBase58() ?? null;
  const chains = (wallet?.adapter as { wallet?: { chains?: readonly string[] } } | undefined)?.wallet?.chains;
  const walletSupportsDevnet = chains === undefined ? null : chains.includes("solana:devnet");
  const st = usePoll(
    owner ? `wallet:${owner}:${version}:${connection.rpcEndpoint}` : null,
    async () => {
      const pk = new PublicKey(owner ?? "");
      const [genesis, sol, usdc] = await Promise.all([
        connection.getGenesisHash(),
        connection.getBalance(pk, "confirmed"),
        usdcBalance(connection, pk),
      ]);
      return { genesis, sol, usdc };
    },
    CHAIN_POLL_MS,
  );
  return {
    connected: owner !== null,
    loading: st.loading,
    error: st.error,
    data: st.data
      ? {
          rpcIsDevnet: st.data.genesis === DEVNET_GENESIS_HASH,
          walletSupportsDevnet,
          solLamports: st.data.sol,
          usdc: st.data.usdc,
        }
      : undefined,
  };
}

export type RoundOnChain = { address: PublicKey; round: ChainRound | null; book: RoundBook | null };

/** One round from chain plus its book (positions per side, house deposits). */
export function useRoundOnChain(indexId: bigint | null, startTs: number | null): PollState<RoundOnChain> {
  const { connection } = useConnection();
  const version = useChainVersion();
  return usePoll(
    indexId !== null && startTs !== null ? `round:${indexId}:${startTs}:${version}` : null,
    async () => {
      const address = roundAddress(indexId ?? 0n, startTs ?? 0);
      const round = await fetchRound(connection, address);
      if (round === null) return { address, round: null, book: null };
      const positions = await fetchRoundPositions(connection, address);
      return { address, round, book: summarizeBook(positions, houseWallet(), roundMatchedTotal(round)) };
    },
    CHAIN_POLL_MS,
  );
}

export type MyPosition = { position: ChainPosition; round: ChainRound | null };

/** The connected wallet's positions with their rounds (one getProgramAccounts + one getMultipleAccounts). */
export function useMyPositions(): PollState<MyPosition[]> & { owner: PublicKey | null } {
  const { connection } = useConnection();
  const { publicKey } = useWallet();
  const version = useChainVersion();
  const owner = publicKey?.toBase58() ?? null;
  const st = usePoll(
    owner ? `positions:${owner}:${version}` : null,
    async () => {
      const positions = await fetchOwnerPositions(connection, new PublicKey(owner ?? ""));
      const rounds = await fetchRounds(
        connection,
        positions.map((p) => p.round),
      );
      return positions.map((p, i) => ({ position: p, round: rounds[i] }));
    },
    CHAIN_POLL_MS,
  );
  return { ...st, owner: publicKey ?? null };
}

// ---------------------------------------------------------------- combos

/** The shared Feed header (universe, epoch, last step). null data = no Feed account. */
export function useFeed(): PollState<ChainFeed | null> {
  const { connection } = useConnection();
  const version = useChainVersion();
  return usePoll(`feed:${version}`, () => fetchFeed(connection), CHAIN_POLL_MS);
}

export type ComboOnChain = { address: PublicKey; round: ChainComboRound | null; book: RoundBook | null; positions: ChainPosition[] };

/** One combo round from chain plus its positions and book. Pass null to skip. */
export function useComboOnChain(address: string | null): PollState<ComboOnChain> {
  const { connection } = useConnection();
  const version = useChainVersion();
  return usePoll(
    address !== null ? `combo:${address}:${version}` : null,
    async () => {
      const pk = new PublicKey(address ?? "");
      const round = await fetchComboRound(connection, pk);
      if (round === null) return { address: pk, round: null, book: null, positions: [] };
      const positions = await fetchComboRoundPositions(connection, pk);
      return { address: pk, round, book: summarizeBook(positions, houseWallet(), roundMatchedTotal(round)), positions };
    },
    CHAIN_POLL_MS,
  );
}

export type MyComboPosition = { position: ChainPosition; round: ChainComboRound | null };

/** The connected wallet's combo positions with their rounds. */
export function useMyComboPositions(): PollState<MyComboPosition[]> & { owner: PublicKey | null } {
  const { connection } = useConnection();
  const { publicKey } = useWallet();
  const version = useChainVersion();
  const owner = publicKey?.toBase58() ?? null;
  const st = usePoll(
    owner ? `combo-positions:${owner}:${version}` : null,
    async () => {
      const positions = await fetchOwnerComboPositions(connection, new PublicKey(owner ?? ""));
      const rounds = await fetchComboRounds(
        connection,
        positions.map((p) => p.round),
      );
      return positions.map((p, i) => ({ position: p, round: rounds[i] }));
    },
    CHAIN_POLL_MS,
  );
  return { ...st, owner: publicKey ?? null };
}
