// Display formatting for fixed-point integers. Money stays in bigint; no floats.

/** Scales from PLAN.md. */
export const USDC_DECIMALS = 6;
export const INDEX_DECIMALS = 9; // index value: 1_000_000_000 = 1.0
export const RET_DECIMALS = 9; // return: 1_000_000_000 = 100%

const pow10 = (n: number): bigint => 10n ** BigInt(n);

/**
 * Round a fixed-point integer with `decimals` to `dp` places (half away from zero)
 * and print it with thousands separators.
 */
export function formatFixed(value: bigint, decimals: number, dp: number): string {
  if (dp > decimals) throw new Error(`formatFixed: dp ${dp} > decimals ${decimals}`);
  const neg = value < 0n;
  const abs = neg ? -value : value;
  const drop = pow10(decimals - dp);
  const rounded = (abs + drop / 2n) / drop; // half away from zero; drop is >= 1
  const unit = pow10(dp);
  const whole = (rounded / unit).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const frac = dp > 0 ? "." + (rounded % unit).toString().padStart(dp, "0") : "";
  return `${neg && rounded !== 0n ? "-" : ""}${whole}${frac}`;
}

export function formatUsdc(baseUnits: bigint): string {
  return `${formatFixed(baseUnits, USDC_DECIMALS, 2)} USDC`;
}

/** Signed USD at 1e6 (trader equity and notional). */
export function formatUsd(micros: bigint): string {
  const s = formatFixed(micros < 0n ? -micros : micros, USDC_DECIMALS, 2);
  return `${micros < 0n && s !== "0.00" ? "-" : ""}$${s}`;
}

/** Signed asset size at 1e8. */
export function formatBaseSize(size: bigint): string {
  return formatFixed(size, 8, 4);
}

export function formatIndex(value: bigint): string {
  return formatFixed(value, INDEX_DECIMALS, 4);
}

/** Return at scale 1e9 as a signed percentage. */
export function formatReturn(r: bigint): string {
  // percent with 2 dp = r * 100 / 1e9 at 2 dp -> value at 1e7 scale shown with 2 dp
  const s = formatFixed(r * 100n, RET_DECIMALS, 2);
  return `${r > 0n ? "+" : ""}${s}%`;
}

/** Basis points as a signed percentage: 123 -> "+1.23%". */
export function formatBpsChange(bps: number | null): string {
  if (bps === null) return "–";
  const s = formatFixed(BigInt(bps), 2, 2);
  return `${bps > 0 ? "+" : ""}${s}%`;
}

/** Weight in basis points (10_000 = 1x) as leverage: 15000 -> "1.50x". */
export function formatWeight(bps: number): string {
  return `${formatFixed(BigInt(bps), 4, 2)}x`;
}

export function shortKey(key: string): string {
  return key.length > 10 ? `${key.slice(0, 4)}…${key.slice(-4)}` : key;
}

export function formatTs(unixSecs: number): string {
  return new Date(unixSecs * 1000).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/**
 * Parse a user-typed USDC amount ("12.5") into base units (12_500_000n).
 * Throws with a readable message on any invalid input.
 */
export function parseUsdcInput(text: string): bigint {
  const t = text.trim();
  if (t === "") throw new Error("Enter an amount.");
  const m = /^(\d+)(?:\.(\d*))?$/.exec(t);
  if (!m) throw new Error("Use digits and an optional decimal point, for example 25.5.");
  const frac = m[2] ?? "";
  if (frac.length > USDC_DECIMALS) throw new Error("USDC has at most 6 decimal places.");
  const units = BigInt(m[1]) * pow10(USDC_DECIMALS) + BigInt(frac.padEnd(USDC_DECIMALS, "0") || "0");
  if (units === 0n) throw new Error("Amount must be greater than zero.");
  if (units > 18_446_744_073_709_551_615n) throw new Error("Amount is larger than a u64.");
  return units;
}
