//! Deposit into or claim from a devnet round (operator test tool).
//!
//! ```sh
//! cargo run -p keeper --example bet -- deposit --owner ~/.config/solana/shadow-devnet-user.json \
//!     --start 1796486400 --side back --amount 10
//! cargo run -p keeper --example bet -- claim --owner ~/.config/solana/shadow-devnet-user.json \
//!     --start 1796486400 --side back
//! # combo rounds: --round is the ComboRound address (GET /combos)
//! cargo run -p keeper --example bet -- deposit-combo --owner <keypair path> \
//!     --round <address> --side back --amount 10
//! cargo run -p keeper --example bet -- claim-combo --owner <keypair path> --round <address> --side back
//! ```
//!
//! RPC: `SHADOW_RPC_URL` (default public devnet). Index: `--index` (default 1).
//! The keypair is read from its path; secret bytes are never printed.

use std::process::ExitCode;

use shadow_client::rpc;
use shadow_client::{Side, USDC_ONE};
use solana_signer::Signer;

const USAGE: &str = "usage: bet deposit|claim --owner <keypair path> --start <round start_ts> \
                     --side back|fade [--amount <whole USDC>] [--index <id>]\n       \
                     bet deposit-combo|claim-combo --owner <keypair path> --round <address> \
                     --side back|fade [--amount <whole USDC>]";

struct Args {
    cmd: String,
    owner: String,
    start: Option<i64>,
    round: Option<shadow_client::Pubkey>,
    side: Side,
    amount: Option<u64>,
    index: u64,
}

fn parse() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().ok_or(USAGE)?;
    let (mut owner, mut start, mut side, mut amount, mut index) = (None, None, None, None, 1u64);
    let mut round = None;
    while let Some(k) = it.next() {
        let v = it
            .next()
            .ok_or_else(|| format!("{k} needs a value\n{USAGE}"))?;
        match k.as_str() {
            "--owner" => owner = Some(v),
            "--start" => start = Some(v.parse::<i64>().map_err(|e| format!("--start {v}: {e}"))?),
            "--side" => {
                side = Some(match v.as_str() {
                    "back" => Side::Back,
                    "fade" => Side::Fade,
                    _ => return Err(format!("--side must be back or fade, got {v}")),
                })
            }
            "--amount" => {
                amount = Some(v.parse::<u64>().map_err(|e| format!("--amount {v}: {e}"))?)
            }
            "--index" => index = v.parse().map_err(|e| format!("--index {v}: {e}"))?,
            "--round" => {
                round = Some(
                    v.parse::<shadow_client::Pubkey>()
                        .map_err(|e| format!("--round {v}: {e}"))?,
                )
            }
            _ => return Err(format!("unknown flag {k}\n{USAGE}")),
        }
    }
    Ok(Args {
        cmd,
        owner: owner.ok_or("--owner is required")?,
        start,
        round,
        side: side.ok_or("--side is required")?,
        amount,
        index,
    })
}

fn base_units(amount: Option<u64>) -> Result<u64, String> {
    let whole = amount.ok_or("deposit needs --amount")?;
    whole
        .checked_mul(USDC_ONE)
        .ok_or_else(|| format!("{whole} USDC overflows"))
}

fn run() -> Result<(), String> {
    let a = parse()?;
    let url = std::env::var("SHADOW_RPC_URL").unwrap_or_else(|_| rpc::DEVNET_URL.to_string());
    let client = rpc::client(&url);
    let owner = rpc::load_keypair(&a.owner).map_err(|e| e.to_string())?;
    let token = shadow_client::usdc_ata(&owner.pubkey());
    let combo = a.cmd.ends_with("-combo");
    let (round, pos) = if combo {
        let round = a.round.ok_or("--round is required for combo commands")?;
        (round, shadow_client::combo_position_pda(&round, &owner.pubkey(), a.side).0)
    } else {
        let start = a.start.ok_or("--start is required")?;
        let index = shadow_client::index_pda(a.index).0;
        let round = shadow_client::round_pda(&index, start).0;
        (round, shadow_client::position_pda(&round, &owner.pubkey(), a.side).0)
    };
    let ix = match a.cmd.as_str() {
        "deposit" => {
            shadow_client::deposit(&owner.pubkey(), &round, &token, a.side, base_units(a.amount)?)
        }
        "claim" => shadow_client::claim(&owner.pubkey(), &round, a.side, &token),
        "deposit-combo" => shadow_client::deposit_combo(
            &owner.pubkey(),
            &round,
            &token,
            a.side,
            base_units(a.amount)?,
        ),
        "claim-combo" => shadow_client::claim_combo(&owner.pubkey(), &round, a.side, &token),
        other => return Err(format!("unknown command {other}\n{USAGE}")),
    };
    let sig = rpc::send(&client, &[ix], &owner, &[]).map_err(|e| e.to_string())?;
    println!(
        "{} owner={} round={round} position={pos} signature={sig}",
        a.cmd,
        owner.pubkey()
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bet: {e}");
            ExitCode::FAILURE
        }
    }
}
