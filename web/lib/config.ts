// Runtime configuration. NEXT_PUBLIC_* values are inlined at build time.

import { parseIndexChainIds } from "./solana";

/** Base URL of the Shadow read API (crates/api). Default is the documented local address. */
export const API_URL: string = (
  process.env.NEXT_PUBLIC_API_URL ?? "http://127.0.0.1:8787"
).replace(/\/+$/, "");

/** Solana RPC for the wallet connection. Shadow runs on devnet. */
export const RPC_URL: string =
  process.env.NEXT_PUBLIC_RPC_URL ?? "https://api.devnet.solana.com";

/** One index step, from PLAN.md (STEP_SECS). Pages poll at this rate. */
export const STEP_SECS = 60;

/** Asset order of every weight vector, from PLAN.md. */
export const ASSETS = ["SOL", "BTC", "ETH"] as const;

/** API id of the one index on the front page ("Top 10 Phoenix traders"). */
export const FEATURED_INDEX_ID: string = (process.env.NEXT_PUBLIC_FEATURED_INDEX ?? "top10-phoenix").trim();

/** "apiId=chainId" pairs, e.g. "top10-phoenix=1" (crates/keeper README: demo index). Parsed by lib/solana.ts. */
export const INDEX_CHAIN_IDS_RAW: string = process.env.NEXT_PUBLIC_INDEX_CHAIN_IDS ?? "top10-phoenix=1";

/**
 * Public key of the house bot wallet, used to show how much the house matched.
 * Empty when unset: the UI then says the house wallet is not configured.
 */
export const HOUSE_WALLET: string = (process.env.NEXT_PUBLIC_HOUSE_WALLET ?? "").trim();

/** The parsed API-to-chain index id map. Throws on a malformed NEXT_PUBLIC_INDEX_CHAIN_IDS. */
export function indexChainIds(): Map<string, bigint> {
  return parseIndexChainIds(INDEX_CHAIN_IDS_RAW);
}
