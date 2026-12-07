// Display-side copies of two rules from PLAN.md (crates/index-math is the source of truth).
// bigint only. Used for previews; the program computes the real amounts.

export type Side = "back" | "fade";

export const RET_ONE = 1_000_000_000n;
/** Payout slope: Back gets a * (1 + 5r), Fade gets a * (1 - 5r). */
export const PAYOUT_K = 5n;

/** Matched part of a deposit: clamp(matched_total - offset, 0, amount). */
export function matchedAmount(offset: bigint, amount: bigint, matchedTotal: bigint): bigint {
  const room = matchedTotal - offset;
  if (room <= 0n) return 0n;
  return room < amount ? room : amount;
}

/**
 * Preview: matched part of a new deposit if the round started right after it.
 * offset = the side total before this deposit.
 */
export function previewMatch(
  side: Side,
  amount: bigint,
  backTotal: bigint,
  fadeTotal: bigint,
): { offset: bigint; matched: bigint; refund: bigint } {
  const newBack = side === "back" ? backTotal + amount : backTotal;
  const newFade = side === "fade" ? fadeTotal + amount : fadeTotal;
  const matchedTotal = newBack < newFade ? newBack : newFade;
  const offset = side === "back" ? backTotal : fadeTotal;
  const matched = matchedAmount(offset, amount, matchedTotal);
  return { offset, matched, refund: amount - matched };
}

/** Payout for a matched stake at round return r (scale 1e9), floored, in [0, 2a]. */
export function payout(stake: bigint, side: Side, r: bigint): bigint {
  const signed = side === "back" ? PAYOUT_K * r : -PAYOUT_K * r;
  let factor = RET_ONE + signed; // scale 1e9, 1e9 = 1x
  if (factor < 0n) factor = 0n;
  if (factor > 2n * RET_ONE) factor = 2n * RET_ONE;
  return (stake * factor) / RET_ONE;
}

/**
 * Amount a position gets on claim (programs/shadow/src/rules.rs `claim_amount`):
 * the full deposit in a refund-only round, else payout(matched) + unmatched refund.
 */
export function claimAmount(
  round: { refundOnly: boolean; matchedTotal: bigint; finalReturn: bigint },
  position: { side: Side; amount: bigint; offset: bigint },
): bigint {
  if (round.refundOnly) return position.amount;
  const matched = matchedAmount(position.offset, position.amount, round.matchedTotal);
  return payout(matched, position.side, round.finalReturn) + (position.amount - matched);
}
