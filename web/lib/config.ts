// Runtime configuration. NEXT_PUBLIC_* values are inlined at build time.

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

/**
 * Public key of the house bot wallet, used to show how much the house matched.
 * Empty when unset: the UI then says the house wallet is not configured.
 */
export const HOUSE_WALLET: string = (process.env.NEXT_PUBLIC_HOUSE_WALLET ?? "").trim();

