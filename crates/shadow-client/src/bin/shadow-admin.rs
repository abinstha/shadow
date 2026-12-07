//! shadow-admin: operator CLI for the Shadow program.
//! Keypairs are passed by path; their secret bytes are never printed.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use shadow_client::rpc::{self, DEVNET_URL};
use shadow_client::*;
use solana_signer::Signer;

#[derive(Parser)]
#[command(name = "shadow-admin", about = "Operator CLI for the Shadow program")]
struct Cli {
    /// RPC URL.
    #[arg(long, env = "SHADOW_RPC_URL", default_value = DEVNET_URL, global = true)]
    url: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create Config, the test-USDC mint and the vault. The admin keypair pays and becomes admin.
    InitConfig {
        #[arg(long, default_value = "~/.config/solana/shadow-devnet-deployer.json")]
        admin: String,
        /// Keeper public key.
        #[arg(long)]
        keeper: Pubkey,
    },
    /// Create an index (admin only). At most 10 members.
    CreateIndex {
        #[arg(long, default_value = "~/.config/solana/shadow-devnet-deployer.json")]
        admin: String,
        #[arg(long)]
        id: u64,
        #[arg(long, num_args = 1.., required = true)]
        members: Vec<Pubkey>,
    },
    /// Mint test USDC to a wallet's associated token account (created if missing).
    /// The `--to` keypair signs and pays the fee.
    Faucet {
        /// Keypair path of the receiving wallet.
        #[arg(long)]
        to: String,
        /// Whole test USDC, 1..=1000.
        #[arg(long)]
        amount: u64,
    },
    /// Open a round (keeper only). `--start` is a unix timestamp, a multiple of 60.
    OpenRound {
        #[arg(long, default_value = "~/.config/solana/shadow-devnet-keeper.json")]
        keeper: String,
        /// Index id.
        #[arg(long)]
        index: u64,
        #[arg(long)]
        start: i64,
        /// Round length in seconds: a multiple of 60 in [300, 86400].
        #[arg(long)]
        duration: u32,
    },
    /// Print config, indexes and rounds.
    Show,
    /// Set the combo universe (admin only). Sends init_feed first if the feed is missing.
    /// Without --traders: ranks the top --top Phoenix traders by net exposure
    /// (ExposureFilter::DEMO, one per owner) at live PRICE_SOURCE prices.
    SetUniverse {
        #[arg(long, default_value = "~/.config/solana/shadow-devnet-deployer.json")]
        admin: String,
        /// Explicit Phoenix trader accounts (5..=20), in slot order.
        #[arg(long, num_args = 1..)]
        traders: Vec<Pubkey>,
        /// Universe size when ranking.
        #[arg(long, default_value_t = UNIVERSE_MAX)]
        top: usize,
        /// Phoenix mainnet RPC for the ranking.
        #[arg(long, env = "SOLANA_MAINNET_RPC", default_value = phoenix_reader::DEFAULT_RPC_URL)]
        phoenix_rpc: String,
        /// Print the universe, send nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Open a combo round (anyone; the payer pays rent).
    OpenCombo {
        #[arg(long, default_value = "~/.config/solana/shadow-devnet-keeper.json")]
        payer: String,
        /// Universe slots, strictly increasing, 5..=10, e.g. 0,1,2,3,4.
        #[arg(long, value_delimiter = ',', num_args = 1.., required = true)]
        members: Vec<u8>,
        /// Unix timestamp, a multiple of 60, in the future, at most 3600 s ahead.
        #[arg(long)]
        start: i64,
        /// Round length in seconds: a multiple of 60 in [300, 1200].
        #[arg(long)]
        duration: u32,
    },
    /// Print the combo feed and every combo round.
    ShowCombos,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let rpc = rpc::client(&cli.url);
    match cli.cmd {
        Cmd::InitConfig { admin, keeper } => {
            let admin = rpc::load_keypair(&admin)?;
            let sig = rpc::send(&rpc, &[init_config(&admin.pubkey(), &keeper)], &admin, &[])?;
            println!("init_config signature: {sig}");
            println!("config PDA: {}", config_pda().0);
            println!("usdc mint:  {}", mint_pda().0);
            println!("vault:      {}", vault_pda().0);
        }
        Cmd::CreateIndex { admin, id, members } => {
            if members.len() > MAX_MEMBERS {
                return Err(ClientError::Input(format!(
                    "{} members given, at most {MAX_MEMBERS}",
                    members.len()
                )));
            }
            let admin = rpc::load_keypair(&admin)?;
            let sig = rpc::send(&rpc, &[create_index(&admin.pubkey(), id, members)], &admin, &[])?;
            println!("create_index signature: {sig}");
            println!("index {id} PDA: {}", index_pda(id).0);
        }
        Cmd::Faucet { to, amount } => {
            let base = usdc_to_base(amount)?;
            let wallet = rpc::load_keypair(&to)?;
            let owner = wallet.pubkey();
            let ata = usdc_ata(&owner);
            let ixs = [create_usdc_ata_idempotent(&owner, &owner), faucet(&owner, &ata, base)];
            let sig = rpc::send(&rpc, &ixs, &wallet, &[])?;
            println!("faucet signature: {sig}");
            println!("minted {amount} test USDC to {owner} (token account {ata})");
        }
        Cmd::OpenRound { keeper, index, start, duration } => {
            let keeper = rpc::load_keypair(&keeper)?;
            let index_key = index_pda(index).0;
            let sig = rpc::send(&rpc, &[open_round(&keeper.pubkey(), &index_key, start, duration)], &keeper, &[])?;
            println!("open_round signature: {sig}");
            println!("round PDA: {}", round_pda(&index_key, start).0);
        }
        Cmd::Show => show(&rpc)?,
        Cmd::SetUniverse { admin, traders, top, phoenix_rpc, dry_run } => {
            set_universe_cmd(&rpc, &admin, traders, top, &phoenix_rpc, dry_run)?
        }
        Cmd::OpenCombo { payer, members, start, duration } => {
            if members.windows(2).any(|w| w[0] >= w[1]) {
                let mut sorted = members.clone();
                sorted.sort_unstable();
                sorted.dedup();
                return Err(ClientError::Input(format!(
                    "members must be strictly increasing (the round PDA uses these bytes); got {members:?}, sorted and distinct: {sorted:?}"
                )));
            }
            let payer = rpc::load_keypair(&payer)?;
            let round = combo_round_pda(&members, start).0;
            let sig = rpc::send(
                &rpc,
                &[open_combo_round(&payer.pubkey(), members.clone(), start, duration)],
                &payer,
                &[],
            )?;
            println!("open_combo_round signature: {sig}");
            println!("combo round PDA: {round} members {members:?} start {start} end {}", start + i64::from(duration));
        }
        Cmd::ShowCombos => show_combos(&rpc)?,
    }
    Ok(())
}

fn set_universe_cmd(
    rpc: &solana_rpc_client::rpc_client::RpcClient,
    admin: &str,
    traders: Vec<Pubkey>,
    top: usize,
    phoenix_rpc: &str,
    dry_run: bool,
) -> Result<()> {
    let traders = if traders.is_empty() {
        let prices = universe::live_prices()?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| ClientError::Input(format!("system clock: {e}")))?
            .as_secs() as i64;
        println!("prices from {} (1e8 scale):", prices.source);
        for (name, q) in ["SOL", "BTC", "ETH"].iter().zip(prices.quotes.iter()) {
            println!("  {name}: {} published {} (age {} s)", q.price_1e8, q.publish_time, now - q.publish_time);
        }
        let p = prices.quotes.map(|q| q.price_1e8);
        let ranked = universe::fetch_and_rank(phoenix_rpc, p, top)?;
        println!("top {top} by net exposure (ExposureFilter::DEMO, one per owner):");
        println!("  slot trader                                       authority                                    equity_usd  w_sol  w_btc  w_eth  net_bps");
        for (i, m) in ranked.iter().enumerate() {
            println!(
                "  {i:>4} {:<44} {:<44} {:>10.2} {:>6} {:>6} {:>6} {:>8}",
                m.trader.to_string(),
                m.authority.to_string(),
                m.equity_quote_lots as f64 / 1e6,
                m.weights[0],
                m.weights[1],
                m.weights[2],
                m.net_exposure_bps
            );
        }
        ranked.into_iter().map(|m| m.trader).collect()
    } else {
        traders
    };
    if !(UNIVERSE_MIN..=UNIVERSE_MAX).contains(&traders.len()) {
        return Err(ClientError::Input(format!(
            "{} traders given, need {UNIVERSE_MIN}..={UNIVERSE_MAX}",
            traders.len()
        )));
    }
    if dry_run {
        println!("dry run: nothing sent");
        return Ok(());
    }
    let admin = rpc::load_keypair(admin)?;
    let feed_key = feed_pda().0;
    let mut ixs = Vec::new();
    if rpc::account_data(rpc, &feed_key)?.is_none() {
        println!("feed {feed_key} missing: sending init_feed in the same transaction");
        ixs.push(init_feed(&admin.pubkey()));
    }
    ixs.push(set_universe(&admin.pubkey(), traders.clone()));
    let sig = rpc::send(rpc, &ixs, &admin, &[])?;
    println!("set_universe signature: {sig}");
    let data = rpc::account_data(rpc, &feed_key)?
        .ok_or_else(|| ClientError::Rpc(format!("feed {feed_key} missing after set_universe")))?;
    let feed = decode_feed(&data)?;
    if feed.universe() != &traders[..] {
        return Err(ClientError::Rpc("feed universe on chain differs from the one sent".into()));
    }
    println!(
        "feed {feed_key}: universe_len {} epoch {} (read back, matches)",
        feed.universe_len, feed.universe_epoch
    );
    Ok(())
}

fn show_combos(rpc: &solana_rpc_client::rpc_client::RpcClient) -> Result<()> {
    let feed_key = feed_pda().0;
    let feed = match rpc::account_data(rpc, &feed_key)? {
        None => {
            println!("feed {feed_key}: not initialized");
            None
        }
        Some(data) => {
            let f = decode_feed(&data)?;
            let filled = f.entries.iter().filter(|e| e.ts != 0).count();
            println!(
                "feed {feed_key}: universe_len {} epoch {} last_ts {} active_rounds {} ring entries {filled}/{FEED_STEPS}",
                f.universe_len, f.universe_epoch, f.last_ts, f.active_rounds
            );
            for (i, t) in f.universe().iter().enumerate() {
                println!("  slot {i:>2} {t}");
            }
            Some(f)
        }
    };
    let mut rounds = Vec::new();
    for (key, data) in rpc::program_accounts(rpc, AccountKind::ComboRound)? {
        rounds.push((key, decode_combo_round(&data)?));
    }
    rounds.sort_by_key(|(_, r)| (r.start_ts, r.members));
    println!("combo rounds: {}", rounds.len());
    for (key, r) in &rounds {
        println!(
            "  combo {key} members {:?} epoch {} start {} end {} ({} s) {:?} back {} fade {} matched {} end_value {} return {} refund_only {} positions {}",
            r.members(),
            r.universe_epoch,
            r.start_ts,
            r.end_ts,
            r.end_ts - r.start_ts,
            r.status,
            r.back_total,
            r.fade_total,
            r.matched_total,
            r.end_value,
            r.final_return,
            r.refund_only,
            r.positions
        );
        if let (Some(f), RoundStatus::Live) = (&feed, r.status) {
            let to = f.last_ts.min(r.end_ts);
            match shadow::combo::replay(f, r.members(), r.start_ts, to, |_, _| {}) {
                Ok(out) => println!(
                    "    live replay to {to}: value {} return {} steps {} gaps {}",
                    out.value, out.final_return, out.steps, out.gap_steps
                ),
                Err(e) => println!("    live replay: {e:?}"),
            }
        }
    }
    Ok(())
}

fn show(rpc: &solana_rpc_client::rpc_client::RpcClient) -> Result<()> {
    println!("program: {PROGRAM_ID}");
    let (cfg_key, _) = config_pda();
    match rpc::account_data(rpc, &cfg_key)? {
        None => println!("config {cfg_key}: not initialized"),
        Some(data) => {
            let c = decode_config(&data)?;
            println!("config {cfg_key}");
            println!("  admin:     {}", c.admin);
            println!("  keeper:    {}", c.keeper);
            println!("  usdc_mint: {}", c.usdc_mint);
            println!("  vault:     {}", c.vault);
            println!("  paused:    {}", c.paused);
        }
    }
    let mut indexes = rpc::program_accounts(rpc, AccountKind::Index)?;
    indexes.sort_by_key(|(k, _)| *k);
    println!("indexes: {}", indexes.len());
    for (key, data) in &indexes {
        let ix = decode_index(data)?;
        let used = ix.rounds.iter().filter(|s| s.used == 1).count();
        println!(
            "  index {} {key}: value {} last_step_ts {} members {} round slots used {used}",
            ix.id,
            ix.value,
            ix.last_step_ts,
            ix.members().len()
        );
        for m in ix.members() {
            println!("    member {m}");
        }
    }
    let mut rounds = Vec::new();
    for (key, data) in rpc::program_accounts(rpc, AccountKind::Round)? {
        rounds.push((key, decode_round(&data)?));
    }
    rounds.sort_by_key(|(_, r)| (r.index, r.start_ts));
    println!("rounds: {}", rounds.len());
    for (key, r) in &rounds {
        println!(
            "  round {key} index {} start {} end {} ({} s) {:?} back {} fade {} matched {} return {} refund_only {} positions {}",
            r.index,
            r.start_ts,
            r.end_ts,
            r.end_ts - r.start_ts,
            r.status,
            r.back_total,
            r.fade_total,
            r.matched_total,
            r.final_return,
            r.refund_only,
            r.positions
        );
    }
    Ok(())
}
