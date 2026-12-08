// Readable text for Shadow program errors, Anchor framework errors, SPL Token
// failures and wallet errors. The raw code and name stay in the message, so no
// detail is lost. Unknown errors keep their original message.

/** Shadow program errors (programs/shadow/src/error.rs). Code = 6000 + position. */
export const SHADOW_ERROR_TEXT: Record<number, { name: string; text: string }> = {
  6000: { name: "NotKeeper", text: "Only the keeper can do this." },
  6001: { name: "NotAdmin", text: "Only the admin can do this." },
  6002: { name: "Paused", text: "Shadow is paused. Deposits are off for now." },
  6003: { name: "FaucetAmount", text: "The faucet gives 1 to 1,000 test USDC per request." },
  6004: { name: "TooManyMembers", text: "An index has at most 10 members." },
  6005: { name: "NotStepAligned", text: "The time is not on a 60-second step." },
  6006: { name: "StepNotAfterLast", text: "This step is not after the last posted step." },
  6007: { name: "StepInFuture", text: "This step is in the future." },
  6008: { name: "ZeroPrice", text: "A price is zero." },
  6009: { name: "PublishTimeDecreased", text: "A price is older than the last one posted." },
  6010: { name: "PublishTimeInFuture", text: "A price has a publish time in the future." },
  6011: { name: "PriceTooOld", text: "A price is more than 120 seconds old." },
  6012: { name: "StartNotInFuture", text: "A round must start in the future, after the last step." },
  6013: { name: "RoundExists", text: "A round with this start time already exists." },
  6014: { name: "RoundSlotsFull", text: "This index has no free round slots." },
  6015: { name: "RoundNotRegistered", text: "This round is not registered on its index." },
  6016: {
    name: "WrongRoundStatus",
    text: "This round is not in the right state for this action (deposits need an open round, claims need a settled round).",
  },
  6017: { name: "DepositClosed", text: "Deposits for this round closed at its start time. Wait for the next round." },
  6018: { name: "ZeroAmount", text: "Enter an amount above zero." },
  6019: { name: "RoundNotStarted", text: "This round has not reached its start time yet." },
  6020: { name: "StartValueMissing", text: "The keeper has not posted the start value yet. Try again in a minute." },
  6021: { name: "EndValueMissing", text: "The keeper has not posted the end value yet. Try again in a minute." },
  6022: { name: "ExpiryNotReached", text: "This round cannot expire yet (24 hours must pass first)." },
  6023: { name: "ValueCaptured", text: "This round has its value: start or settle it, do not expire it." },
  6024: { name: "AlreadyClaimed", text: "You already claimed this position." },
  6025: { name: "PayoutExceedsDeposits", text: "This claim would pay more than the round holds. Please report this bug." },
  6026: { name: "Overflow", text: "Arithmetic overflow in the program." },
  6027: { name: "MathOverflow", text: "Index math overflow in the program." },
  6028: { name: "MathZeroPrice", text: "Index math got a zero price." },
  6029: { name: "MathDivByZero", text: "Index math divided by zero." },
  6030: { name: "RoundDuration", text: "A round must last 5 minutes to 24 hours, in whole minutes." },
  6031: { name: "UniverseSize", text: "The trader universe needs 5 to 20 distinct traders." },
  6032: { name: "ComboRoundsActive", text: "The universe cannot change while a combo round is open or live." },
  6033: {
    name: "ComboMembers",
    text: "A combo needs 5 to 10 different traders from the universe, in increasing slot order.",
  },
  6034: { name: "ComboDuration", text: "A combo round lasts 5 to 20 minutes, in whole minutes." },
  6035: { name: "ComboStartTooFar", text: "A combo round can start at most 1 hour ahead." },
  6036: { name: "FeedNotReached", text: "The keeper has not posted the feed up to this round's end yet. Try again in a minute." },
  6037: {
    name: "FeedRingPassed",
    text: "This combo round was not settled in time and can no longer settle. It can only expire with full refunds.",
  },
  6038: { name: "ComboCanSettle", text: "This combo round can still settle, so it cannot expire." },
};

/** Anchor framework errors a user can hit through faucet, deposit or claim. */
const ANCHOR_ERROR_TEXT: Record<number, string> = {
  2001: "An account does not belong to this position or round.",
  2003: "An account check failed.",
  2006: "An account address does not match its seeds.",
  2012: "An account address does not match the program config.",
  2014: "Your token account is not a test USDC account.",
  2015: "Your token account belongs to another wallet.",
  3007: "An account belongs to the wrong program.",
  3012: "An account does not exist yet (for example, your test USDC account). Use the faucet first.",
};

type ErrLike = {
  name?: unknown;
  message?: unknown;
  code?: unknown;
  logs?: unknown;
  transactionLogs?: unknown;
  error?: { errorCode?: { code?: unknown; number?: unknown } };
};

function logsOf(e: ErrLike): string[] {
  const l = Array.isArray(e.logs) ? e.logs : Array.isArray(e.transactionLogs) ? e.transactionLogs : [];
  return l.filter((x): x is string => typeof x === "string");
}

function codeText(n: number, name?: string): string | null {
  const shadow = SHADOW_ERROR_TEXT[n];
  if (shadow) return `${shadow.text} [${shadow.name} ${n}]`;
  const anchor = ANCHOR_ERROR_TEXT[n];
  if (anchor) return `${anchor} [${name ?? "Anchor"} ${n}]`;
  return null;
}

/**
 * One readable line for an error thrown by a Shadow transaction.
 * Order: Anchor/Shadow error codes, known log patterns, wallet errors, the original message.
 */
export function describeError(err: unknown): string {
  if (typeof err !== "object" || err === null) return String(err);
  const e = err as ErrLike;
  const message = typeof e.message === "string" ? e.message : String(err);

  // AnchorError (parsed from logs) has error.errorCode; ProgramError has a numeric code.
  const ec = e.error?.errorCode;
  if (ec && typeof ec.number === "number") {
    const t = codeText(ec.number, typeof ec.code === "string" ? ec.code : undefined);
    if (t) return t;
    return `Program error ${String(ec.code)} (${ec.number}): ${message}`;
  }
  if (typeof e.code === "number") {
    const t = codeText(e.code);
    if (t) return t;
  }

  const logs = logsOf(e).join("\n");
  const all = `${message}\n${logs}`;
  if (/already in use/.test(all)) {
    return "You already have a position on this side of this round. Each wallet deposits once per side per round.";
  }
  if (/insufficient funds/i.test(logs) || /Program TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA failed: custom program error: 0x1\b/.test(all)) {
    return "Not enough test USDC in your wallet. Use the faucet first.";
  }
  if (/no record of a prior credit/i.test(all) || /insufficient lamports/i.test(all)) {
    return "Your wallet has no devnet SOL for the network fee. Get devnet SOL at faucet.solana.com.";
  }
  const name = typeof e.name === "string" ? e.name : "";
  if (name === "WalletSignTransactionError" || /user rejected|rejected the request|declined/i.test(message)) {
    return "You rejected the transaction in your wallet.";
  }
  if (name === "WalletNotConnectedError") return "Connect a wallet first.";
  // The blockhash is ~60-90 s old by the time a slow wallet approval comes back; the RPC refuses it before sending.
  if (/blockhash not found/i.test(all)) {
    return "The transaction expired while it waited for your wallet, so nothing was sent. Try again and approve it within a minute.";
  }
  if (name === "TransactionExpiredBlockheightExceededError" || /block height exceeded/i.test(message)) {
    return "The transaction expired before it was confirmed. Check the explorer, then try again.";
  }
  return message;
}
