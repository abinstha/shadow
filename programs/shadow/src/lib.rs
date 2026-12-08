//! Shadow on-chain program: Back or Fade an index of Phoenix perp traders.
//! See PLAN.md and this crate's README.md. Business rules live in `rules`.
#![allow(unexpected_cfgs)]

use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, MintTo, Token, TokenAccount, TransferChecked};
use index_math::ASSETS;

pub mod combo;
pub mod constants;
pub mod error;
pub mod rules;
pub mod state;

use constants::*;
use state::*;

// Devnet program id (keypair: target/deploy/shadow-keypair.json, local only).
declare_id!("AHKS65kr35WyjW81gFYxh1cPS3XacFvq2pUvHurkn9iS");

#[program]
pub mod shadow {
    use super::*;

    /// Creates config, the test-USDC mint and the vault. The payer becomes admin.
    pub fn init_config(ctx: Context<InitConfig>, keeper: Pubkey) -> Result<()> {
        let c = &mut ctx.accounts.config;
        c.admin = ctx.accounts.admin.key();
        c.keeper = keeper;
        c.usdc_mint = ctx.accounts.usdc_mint.key();
        c.vault = ctx.accounts.vault.key();
        c.paused = false;
        c.bump = ctx.bumps.config;
        Ok(())
    }

    /// Mints up to FAUCET_MAX test USDC to any token account of the test mint.
    pub fn faucet(ctx: Context<Faucet>, amount: u64) -> Result<()> {
        rules::check_faucet_amount(amount)?;
        let bump = [ctx.accounts.config.bump];
        let seeds: &[&[u8]] = &[CONFIG_SEED, &bump];
        let signer = [seeds];
        token::mint_to(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.key(),
                MintTo {
                    mint: ctx.accounts.usdc_mint.to_account_info(),
                    to: ctx.accounts.to.to_account_info(),
                    authority: ctx.accounts.config.to_account_info(),
                },
                &signer,
            ),
            amount,
        )
    }

    /// Admin creates an index. Members are informational (at most 10).
    pub fn create_index(ctx: Context<CreateIndex>, id: u64, members: Vec<Pubkey>) -> Result<()> {
        rules::check_admin(&ctx.accounts.config, ctx.accounts.admin.key)?;
        let mut index = ctx.accounts.index.load_init()?;
        *index = IndexAccount::fresh(id, ctx.bumps.index);
        rules::init_index(&mut index, &members)?;
        Ok(())
    }

    /// Keeper opens a round: step-aligned start in the future,
    /// end = start + duration_secs (a multiple of 60 in [300, 86_400]).
    pub fn open_round(ctx: Context<OpenRound>, start_ts: i64, duration_secs: u32) -> Result<()> {
        rules::check_keeper(&ctx.accounts.config, ctx.accounts.keeper.key)?;
        let now = Clock::get()?.unix_timestamp;
        let mut index = ctx.accounts.index.load_mut()?;
        let end_ts = rules::open_round(&mut index, start_ts, duration_secs, now)?;
        let round = &mut ctx.accounts.round;
        **round = Round::new(ctx.accounts.index.key(), start_ts, end_ts, ctx.bumps.round);
        emit!(RoundOpened {
            index: ctx.accounts.index.key(),
            round: round.key(),
            start_ts,
            end_ts,
        });
        Ok(())
    }

    /// Deposit test USDC on one side before start_ts.
    pub fn deposit(ctx: Context<Deposit>, side: Side, amount: u64) -> Result<()> {
        rules::check_not_paused(&ctx.accounts.config)?;
        let now = Clock::get()?.unix_timestamp;
        let offset = rules::deposit(&mut ctx.accounts.round, side, amount, now)?;
        let p = &mut ctx.accounts.position;
        p.owner = ctx.accounts.owner.key();
        p.round = ctx.accounts.round.key();
        p.side = side;
        p.amount = amount;
        p.offset = offset;
        p.claimed = false;
        p.bump = ctx.bumps.position;
        token::transfer_checked(
            CpiContext::new(
                ctx.accounts.token_program.key(),
                TransferChecked {
                    from: ctx.accounts.owner_token.to_account_info(),
                    mint: ctx.accounts.usdc_mint.to_account_info(),
                    to: ctx.accounts.vault.to_account_info(),
                    authority: ctx.accounts.owner.to_account_info(),
                },
            ),
            amount,
            USDC_DECIMALS,
        )?;
        emit!(Deposited {
            round: ctx.accounts.round.key(),
            owner: ctx.accounts.owner.key(),
            side,
            amount,
            offset,
        });
        Ok(())
    }

    /// Fixes matched_total and the start value (captured by post_step at start_ts).
    /// Permissionless.
    pub fn start_round(ctx: Context<StartRound>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let mut index = ctx.accounts.index.load_mut()?;
        let round = &mut ctx.accounts.round;
        rules::start_round(&mut index, round, now)?;
        emit!(RoundStarted {
            round: round.key(),
            start_value: round.start_value,
            matched_total: round.matched_total,
            refund_only: round.refund_only,
        });
        Ok(())
    }

    /// Keeper posts one step. The program applies lag, clip and the combined limit.
    pub fn post_step(
        ctx: Context<PostStep>,
        step_ts: i64,
        observed_weights: [i32; 3],
        prices: [u64; ASSETS],
        publish_times: [i64; ASSETS],
    ) -> Result<()> {
        rules::check_keeper(&ctx.accounts.config, ctx.accounts.keeper.key)?;
        rules::check_not_paused(&ctx.accounts.config)?;
        let now = Clock::get()?.unix_timestamp;
        let mut index = ctx.accounts.index.load_mut()?;
        let input = rules::StepInput {
            step_ts,
            observed_weights,
            prices,
            publish_times,
        };
        let out = rules::post_step(&mut index, &input, now)?;
        emit!(StepPosted {
            index: ctx.accounts.index.key(),
            step_ts,
            contiguous: out.contiguous,
            applied: out.applied,
            limit_bps: out.limit_bps,
            rho: out.rho,
            value: out.value,
        });
        Ok(())
    }

    /// Stores the end value (captured by post_step at end_ts) and final return.
    /// Permissionless.
    pub fn settle_round(ctx: Context<SettleRound>) -> Result<()> {
        let mut index = ctx.accounts.index.load_mut()?;
        let round = &mut ctx.accounts.round;
        rules::settle_round(&mut index, round)?;
        emit!(RoundSettled {
            round: round.key(),
            end_value: round.end_value,
            final_return: round.final_return,
        });
        Ok(())
    }

    /// Exit path when post_step stops: refunds every deposit of a round whose
    /// start (or end) value is still missing EXPIRE_AFTER_SECS after start_ts
    /// (or end_ts). Permissionless and not blocked by pause.
    pub fn expire_round(ctx: Context<ExpireRound>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let mut index = ctx.accounts.index.load_mut()?;
        let round = &mut ctx.accounts.round;
        rules::expire_round(&mut index, round, now)?;
        emit!(RoundExpired {
            round: round.key(),
            expired_at: now,
        });
        Ok(())
    }

    /// Pays matched payout plus refund. One claim per position.
    pub fn claim(ctx: Context<Claim>) -> Result<()> {
        let pay = rules::claim(&mut ctx.accounts.round, &mut ctx.accounts.position)?;
        if pay > 0 {
            let bump = [ctx.accounts.config.bump];
            let seeds: &[&[u8]] = &[CONFIG_SEED, &bump];
            let signer = [seeds];
            token::transfer_checked(
                CpiContext::new_with_signer(
                    ctx.accounts.token_program.key(),
                    TransferChecked {
                        from: ctx.accounts.vault.to_account_info(),
                        mint: ctx.accounts.usdc_mint.to_account_info(),
                        to: ctx.accounts.owner_token.to_account_info(),
                        authority: ctx.accounts.config.to_account_info(),
                    },
                    &signer,
                ),
                pay,
                USDC_DECIMALS,
            )?;
        }
        emit!(Claimed {
            round: ctx.accounts.round.key(),
            owner: ctx.accounts.owner.key(),
            amount: pay,
        });
        Ok(())
    }

    /// Admin sets the pause flag. Paused blocks deposit and post_step.
    pub fn pause(ctx: Context<Pause>, paused: bool) -> Result<()> {
        rules::check_admin(&ctx.accounts.config, ctx.accounts.admin.key)?;
        ctx.accounts.config.paused = paused;
        Ok(())
    }

    // ------------------------------------------------------------ Round 3: open combos

    /// Admin creates the shared combo feed (PDA `["feed"]`, zero-copy, about 9.4 KB).
    pub fn init_feed(ctx: Context<InitFeed>) -> Result<()> {
        rules::check_admin(&ctx.accounts.config, ctx.accounts.admin.key)?;
        // The account is zero-filled by init; only the bump needs setting
        // (building a whole Feed on the 4 KB BPF stack would overflow it).
        let mut feed = ctx.accounts.feed.load_init()?;
        feed.bump = ctx.bumps.feed;
        Ok(())
    }

    /// Admin sets the universe (5..=20 distinct traders). Refused while any combo
    /// round is Open or Live. Clears the feed ring.
    pub fn set_universe(ctx: Context<SetUniverse>, traders: Vec<Pubkey>) -> Result<()> {
        let mut feed = ctx.accounts.feed.load_mut()?;
        combo::set_universe(&ctx.accounts.config, ctx.accounts.admin.key, &mut feed, &traders)?;
        emit!(UniverseSet {
            universe_len: feed.universe_len,
            universe_epoch: feed.universe_epoch,
        });
        Ok(())
    }

    /// Keeper posts one feed step: prices and every universe trader's weights.
    /// Same input rules as post_step. Blocked by pause.
    pub fn post_feed(
        ctx: Context<PostFeed>,
        step_ts: i64,
        prices: [u64; ASSETS],
        publish_times: [i64; ASSETS],
        weights: [[i32; 3]; UNIVERSE_MAX],
    ) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let mut feed = ctx.accounts.feed.load_mut()?;
        let input = combo::FeedInput {
            step_ts,
            prices,
            publish_times,
            weights,
        };
        combo::post_feed(&ctx.accounts.config, ctx.accounts.keeper.key, &mut feed, &input, now)?;
        emit!(FeedPosted { step_ts });
        Ok(())
    }

    /// Anyone opens a combo round; the payer pays rent. `members`: 5..=10 universe
    /// slots, strictly increasing. Step-aligned start in the future (at most 1 h
    /// ahead), duration a multiple of 60 in [300, 1200]. Blocked by pause.
    pub fn open_combo_round(
        ctx: Context<OpenComboRound>,
        members: Vec<u8>,
        start_ts: i64,
        duration_secs: u32,
    ) -> Result<()> {
        rules::check_not_paused(&ctx.accounts.config)?;
        let now = Clock::get()?.unix_timestamp;
        let mut feed = ctx.accounts.feed.load_mut()?;
        let round = combo::open_combo_round(
            &mut feed,
            &members,
            start_ts,
            duration_secs,
            now,
            ctx.accounts.payer.key(),
            ctx.bumps.round,
        )?;
        let end_ts = round.end_ts;
        let universe_epoch = round.universe_epoch;
        ctx.accounts.round.set_inner(round);
        emit!(ComboOpened {
            round: ctx.accounts.round.key(),
            opener: ctx.accounts.payer.key(),
            members,
            universe_epoch,
            start_ts,
            end_ts,
        });
        Ok(())
    }

    /// Deposit test USDC on one side of a combo round before start_ts.
    pub fn deposit_combo(ctx: Context<DepositCombo>, side: Side, amount: u64) -> Result<()> {
        rules::check_not_paused(&ctx.accounts.config)?;
        let now = Clock::get()?.unix_timestamp;
        let offset = combo::deposit_combo(&mut ctx.accounts.round, side, amount, now)?;
        let p = &mut ctx.accounts.position;
        p.owner = ctx.accounts.owner.key();
        p.round = ctx.accounts.round.key();
        p.side = side;
        p.amount = amount;
        p.offset = offset;
        p.claimed = false;
        p.bump = ctx.bumps.position;
        token::transfer_checked(
            CpiContext::new(
                ctx.accounts.token_program.key(),
                TransferChecked {
                    from: ctx.accounts.owner_token.to_account_info(),
                    mint: ctx.accounts.usdc_mint.to_account_info(),
                    to: ctx.accounts.vault.to_account_info(),
                    authority: ctx.accounts.owner.to_account_info(),
                },
            ),
            amount,
            USDC_DECIMALS,
        )?;
        emit!(ComboDeposited {
            round: ctx.accounts.round.key(),
            owner: ctx.accounts.owner.key(),
            side,
            amount,
            offset,
        });
        Ok(())
    }

    /// Anyone, at or after start_ts: fixes matched_total (one side empty: refund-only).
    pub fn start_combo_round(ctx: Context<ComboRoundOp>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let mut feed = ctx.accounts.feed.load_mut()?;
        let round = &mut ctx.accounts.round;
        combo::start_combo_round(&mut feed, round, now)?;
        emit!(ComboStarted {
            round: round.key(),
            matched_total: round.matched_total,
            refund_only: round.refund_only,
        });
        Ok(())
    }

    /// Anyone, after end_ts: replays every step of the round from the feed ring.
    pub fn settle_combo_round(ctx: Context<ComboRoundOp>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let mut feed = ctx.accounts.feed.load_mut()?;
        let round = &mut ctx.accounts.round;
        let out = combo::settle_combo_round(&mut feed, round, now)?;
        emit!(ComboSettled {
            round: round.key(),
            end_value: out.value,
            final_return: out.final_return,
            steps: out.steps,
            gap_steps: out.gap_steps,
            no_weight_steps: out.no_weight_steps,
        });
        Ok(())
    }

    /// Anyone: full refunds when the round cannot settle (ring passed, or 24 h
    /// after end_ts with the feed short of end_ts). Not blocked by pause.
    pub fn expire_combo_round(ctx: Context<ComboRoundOp>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let mut feed = ctx.accounts.feed.load_mut()?;
        let round = &mut ctx.accounts.round;
        combo::expire_combo_round(&mut feed, round, now)?;
        emit!(ComboExpired {
            round: round.key(),
            expired_at: now,
        });
        Ok(())
    }

    /// Pays matched payout plus refund of a combo position. One claim per position.
    pub fn claim_combo(ctx: Context<ClaimCombo>) -> Result<()> {
        let pay = combo::claim_combo(&mut ctx.accounts.round, &mut ctx.accounts.position)?;
        if pay > 0 {
            let bump = [ctx.accounts.config.bump];
            let seeds: &[&[u8]] = &[CONFIG_SEED, &bump];
            let signer = [seeds];
            token::transfer_checked(
                CpiContext::new_with_signer(
                    ctx.accounts.token_program.key(),
                    TransferChecked {
                        from: ctx.accounts.vault.to_account_info(),
                        mint: ctx.accounts.usdc_mint.to_account_info(),
                        to: ctx.accounts.owner_token.to_account_info(),
                        authority: ctx.accounts.config.to_account_info(),
                    },
                    &signer,
                ),
                pay,
                USDC_DECIMALS,
            )?;
        }
        emit!(ComboClaimed {
            round: ctx.accounts.round.key(),
            owner: ctx.accounts.owner.key(),
            amount: pay,
        });
        Ok(())
    }
}

// ---------------------------------------------------------------- accounts

#[derive(Accounts)]
pub struct InitConfig<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(init, payer = admin, space = 8 + Config::INIT_SPACE, seeds = [CONFIG_SEED], bump)]
    pub config: Account<'info, Config>,
    #[account(
        init,
        payer = admin,
        seeds = [MINT_SEED],
        bump,
        mint::decimals = USDC_DECIMALS,
        mint::authority = config,
    )]
    pub usdc_mint: Account<'info, Mint>,
    #[account(
        init,
        payer = admin,
        seeds = [VAULT_SEED],
        bump,
        token::mint = usdc_mint,
        token::authority = config,
    )]
    pub vault: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Faucet<'info> {
    pub user: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, address = config.usdc_mint)]
    pub usdc_mint: Account<'info, Mint>,
    #[account(mut, token::mint = usdc_mint)]
    pub to: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct CreateIndex<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(
        init,
        payer = admin,
        space = 8 + core::mem::size_of::<IndexAccount>(),
        seeds = [INDEX_SEED, &id.to_le_bytes()],
        bump,
    )]
    pub index: AccountLoader<'info, IndexAccount>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(start_ts: i64)]
pub struct OpenRound<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub index: AccountLoader<'info, IndexAccount>,
    #[account(
        init,
        payer = keeper,
        space = 8 + Round::INIT_SPACE,
        seeds = [ROUND_SEED, index.key().as_ref(), &start_ts.to_le_bytes()],
        bump,
    )]
    pub round: Account<'info, Round>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(side: Side)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub round: Account<'info, Round>,
    #[account(
        init,
        payer = owner,
        space = 8 + Position::INIT_SPACE,
        seeds = [POSITION_SEED, round.key().as_ref(), owner.key().as_ref(), &[side.seed()]],
        bump,
    )]
    pub position: Account<'info, Position>,
    #[account(address = config.usdc_mint)]
    pub usdc_mint: Account<'info, Mint>,
    #[account(mut, token::mint = usdc_mint, token::authority = owner)]
    pub owner_token: Account<'info, TokenAccount>,
    #[account(mut, address = config.vault)]
    pub vault: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct StartRound<'info> {
    #[account(mut)]
    pub index: AccountLoader<'info, IndexAccount>,
    #[account(mut, has_one = index)]
    pub round: Account<'info, Round>,
}

#[derive(Accounts)]
pub struct PostStep<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub index: AccountLoader<'info, IndexAccount>,
}

#[derive(Accounts)]
pub struct SettleRound<'info> {
    #[account(mut)]
    pub index: AccountLoader<'info, IndexAccount>,
    #[account(mut, has_one = index)]
    pub round: Account<'info, Round>,
}

#[derive(Accounts)]
pub struct ExpireRound<'info> {
    #[account(mut)]
    pub index: AccountLoader<'info, IndexAccount>,
    #[account(mut, has_one = index)]
    pub round: Account<'info, Round>,
}

#[derive(Accounts)]
pub struct Claim<'info> {
    pub owner: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub round: Account<'info, Round>,
    #[account(mut, has_one = owner, has_one = round)]
    pub position: Account<'info, Position>,
    #[account(address = config.usdc_mint)]
    pub usdc_mint: Account<'info, Mint>,
    #[account(mut, token::mint = usdc_mint, token::authority = owner)]
    pub owner_token: Account<'info, TokenAccount>,
    #[account(mut, address = config.vault)]
    pub vault: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Pause<'info> {
    pub admin: Signer<'info>,
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
}

#[derive(Accounts)]
pub struct InitFeed<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(
        init,
        payer = admin,
        space = 8 + core::mem::size_of::<Feed>(),
        seeds = [FEED_SEED],
        bump,
    )]
    pub feed: AccountLoader<'info, Feed>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct SetUniverse<'info> {
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, seeds = [FEED_SEED], bump)]
    pub feed: AccountLoader<'info, Feed>,
}

#[derive(Accounts)]
pub struct PostFeed<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, seeds = [FEED_SEED], bump)]
    pub feed: AccountLoader<'info, Feed>,
}

#[derive(Accounts)]
#[instruction(members: Vec<u8>, start_ts: i64)]
pub struct OpenComboRound<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, seeds = [FEED_SEED], bump)]
    pub feed: AccountLoader<'info, Feed>,
    #[account(
        init,
        payer = payer,
        space = 8 + ComboRound::INIT_SPACE,
        seeds = [COMBO_SEED, members.as_slice(), &start_ts.to_le_bytes()],
        bump,
    )]
    pub round: Account<'info, ComboRound>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(side: Side)]
pub struct DepositCombo<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub round: Account<'info, ComboRound>,
    #[account(
        init,
        payer = owner,
        space = 8 + ComboPosition::INIT_SPACE,
        seeds = [COMBO_POSITION_SEED, round.key().as_ref(), owner.key().as_ref(), &[side.seed()]],
        bump,
    )]
    pub position: Account<'info, ComboPosition>,
    #[account(address = config.usdc_mint)]
    pub usdc_mint: Account<'info, Mint>,
    #[account(mut, token::mint = usdc_mint, token::authority = owner)]
    pub owner_token: Account<'info, TokenAccount>,
    #[account(mut, address = config.vault)]
    pub vault: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

/// start_combo_round, settle_combo_round and expire_combo_round (permissionless).
#[derive(Accounts)]
pub struct ComboRoundOp<'info> {
    #[account(mut, seeds = [FEED_SEED], bump)]
    pub feed: AccountLoader<'info, Feed>,
    #[account(mut)]
    pub round: Account<'info, ComboRound>,
}

#[derive(Accounts)]
pub struct ClaimCombo<'info> {
    pub owner: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub round: Account<'info, ComboRound>,
    #[account(mut, has_one = owner, has_one = round)]
    pub position: Account<'info, ComboPosition>,
    #[account(address = config.usdc_mint)]
    pub usdc_mint: Account<'info, Mint>,
    #[account(mut, token::mint = usdc_mint, token::authority = owner)]
    pub owner_token: Account<'info, TokenAccount>,
    #[account(mut, address = config.vault)]
    pub vault: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

// ---------------------------------------------------------------- events

#[event]
pub struct RoundOpened {
    pub index: Pubkey,
    pub round: Pubkey,
    pub start_ts: i64,
    pub end_ts: i64,
}

#[event]
pub struct Deposited {
    pub round: Pubkey,
    pub owner: Pubkey,
    pub side: Side,
    pub amount: u64,
    pub offset: u64,
}

#[event]
pub struct RoundStarted {
    pub round: Pubkey,
    pub start_value: u64,
    pub matched_total: u64,
    pub refund_only: bool,
}

#[event]
pub struct StepPosted {
    pub index: Pubkey,
    pub step_ts: i64,
    pub contiguous: bool,
    pub applied: [i32; 3],
    pub limit_bps: u32,
    pub rho: [i64; ASSETS],
    pub value: u64,
}

#[event]
pub struct RoundSettled {
    pub round: Pubkey,
    pub end_value: u64,
    pub final_return: i64,
}

#[event]
pub struct RoundExpired {
    pub round: Pubkey,
    pub expired_at: i64,
}

#[event]
pub struct Claimed {
    pub round: Pubkey,
    pub owner: Pubkey,
    pub amount: u64,
}

#[event]
pub struct UniverseSet {
    pub universe_len: u64,
    pub universe_epoch: u64,
}

#[event]
pub struct FeedPosted {
    pub step_ts: i64,
}

#[event]
pub struct ComboOpened {
    pub round: Pubkey,
    pub opener: Pubkey,
    pub members: Vec<u8>,
    pub universe_epoch: u64,
    pub start_ts: i64,
    pub end_ts: i64,
}

#[event]
pub struct ComboDeposited {
    pub round: Pubkey,
    pub owner: Pubkey,
    pub side: Side,
    pub amount: u64,
    pub offset: u64,
}

#[event]
pub struct ComboStarted {
    pub round: Pubkey,
    pub matched_total: u64,
    pub refund_only: bool,
}

#[event]
pub struct ComboSettled {
    pub round: Pubkey,
    pub end_value: u64,
    pub final_return: i64,
    pub steps: u32,
    pub gap_steps: u32,
    pub no_weight_steps: u32,
}

#[event]
pub struct ComboExpired {
    pub round: Pubkey,
    pub expired_at: i64,
}

#[event]
pub struct ComboClaimed {
    pub round: Pubkey,
    pub owner: Pubkey,
    pub amount: u64,
}
