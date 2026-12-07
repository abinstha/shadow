use anchor_lang::prelude::*;
use index_math::MathError;

#[error_code]
pub enum ShadowError {
    #[msg("signer is not the configured keeper")]
    NotKeeper,
    #[msg("signer is not the configured admin")]
    NotAdmin,
    #[msg("program is paused")]
    Paused,
    #[msg("faucet amount must be in 1..=FAUCET_MAX (1,000 USDC)")]
    FaucetAmount,
    #[msg("index has more than MAX_MEMBERS (10) members")]
    TooManyMembers,
    #[msg("timestamp is not a positive multiple of STEP_SECS")]
    NotStepAligned,
    #[msg("step_ts must be greater than the last step")]
    StepNotAfterLast,
    #[msg("step_ts is in the future")]
    StepInFuture,
    #[msg("price is zero")]
    ZeroPrice,
    #[msg("publish_time is before the last publish_time of this asset")]
    PublishTimeDecreased,
    #[msg("publish_time is in the future")]
    PublishTimeInFuture,
    #[msg("publish_time is more than MAX_PRICE_AGE_SECS (120 s) before step_ts")]
    PriceTooOld,
    #[msg("round start must be in the future and after the last step")]
    StartNotInFuture,
    #[msg("a round with this start_ts is already registered on the index")]
    RoundExists,
    #[msg("all round slots on the index are in use")]
    RoundSlotsFull,
    #[msg("round is not registered on this index")]
    RoundNotRegistered,
    #[msg("round is not in the required status")]
    WrongRoundStatus,
    #[msg("deposits close at start_ts")]
    DepositClosed,
    #[msg("amount must be greater than zero")]
    ZeroAmount,
    #[msg("round has not reached start_ts yet")]
    RoundNotStarted,
    #[msg("no index value posted at or after start_ts yet")]
    StartValueMissing,
    #[msg("no index value posted at or after end_ts yet")]
    EndValueMissing,
    #[msg("round cannot expire yet: EXPIRE_AFTER_SECS have not passed since the missing value's timestamp")]
    ExpiryNotReached,
    #[msg("round value was captured: use start_round or settle_round, not expire_round")]
    ValueCaptured,
    #[msg("position already claimed")]
    AlreadyClaimed,
    #[msg("claims would exceed the round's deposits")]
    PayoutExceedsDeposits,
    #[msg("arithmetic overflow")]
    Overflow,
    #[msg("index math: overflow or result out of range")]
    MathOverflow,
    #[msg("index math: zero price")]
    MathZeroPrice,
    #[msg("index math: division by zero")]
    MathDivByZero,
    // Appended last so existing error codes (6000 + position) keep their numbers.
    #[msg("duration_secs must be a multiple of 60 in [MIN_ROUND_SECS, MAX_ROUND_SECS] = [300, 86400]")]
    RoundDuration,
    // Round 3 (open combos). Appended so codes 6000-6030 keep their numbers.
    #[msg("universe must hold UNIVERSE_MIN..=UNIVERSE_MAX (5..=20) distinct, non-default traders")]
    UniverseSize,
    #[msg("set_universe is refused while a combo round is Open or Live")]
    ComboRoundsActive,
    #[msg("combo members must be 5..=10 universe slots, strictly increasing, each < universe_len")]
    ComboMembers,
    #[msg("combo duration_secs must be a multiple of 60 in [COMBO_MIN_SECS, COMBO_MAX_SECS] = [300, 1200]")]
    ComboDuration,
    #[msg("combo start_ts is more than COMBO_MAX_LEAD_SECS (3600 s) ahead")]
    ComboStartTooFar,
    #[msg("feed has not reached end_ts yet: wait for post_feed")]
    FeedNotReached,
    #[msg("feed ring no longer holds start_ts - 2 steps: the round cannot settle, use expire_combo_round")]
    FeedRingPassed,
    #[msg("combo round can still settle: use settle_combo_round, not expire_combo_round")]
    ComboCanSettle,
}

impl From<MathError> for ShadowError {
    fn from(e: MathError) -> Self {
        match e {
            MathError::Overflow => ShadowError::MathOverflow,
            MathError::ZeroPrice => ShadowError::MathZeroPrice,
            MathError::DivByZero => ShadowError::MathDivByZero,
        }
    }
}

/// Maps a math error to a program error and logs which operation failed.
pub fn math(op: &'static str) -> impl FnOnce(MathError) -> ShadowError {
    move |e| {
        msg!("index-math error in {}: {}", op, e);
        ShadowError::from(e)
    }
}
