//! Print Phoenix account sizes, active trader count, the top traders with
//! equity and Shadow weights, and the equal-weight basket of those traders.
//!
//! ```text
//! cargo run -p phoenix-reader --example top_traders -- [rpc_url]
//!     --price-source fixed --prices <SOL_1e8>,<BTC_1e8>,<ETH_1e8>
//!   | --price-source phoenix-mark
//!   [--rank net-exposure|open-size|tracked-open-size|equity] [--top N]
//!   [--min-equity-usd USD] [--min-net-exposure-bps BPS]
//!   [--save-fixture DIR]
//! ```
//!
//! `net-exposure` (default) is the "Top 10 Phoenix traders" demo index:
//! Σ|w| over SOL/BTC/ETH, equity >= $1,000, >= 100 bps, one account per owner.
//!
//! The price source is explicit: there is no default and no fallback.
//! Pyth prices come from Shadow's `price-feed` crate; pass them with
//! `--price-source fixed --prices ...` until the keeper wires it in.

use std::path::PathBuf;
use std::process::ExitCode;

use phoenix_reader::{
    authority_from_trader_account, decode_snapshot, fetch_authorities, fetch_candidate_authorities,
    fetch_raw, net_exposure_bps, phoenix_mark_prices_1e8, rank_top_by_equity,
    rank_top_by_net_exposure, rank_top_by_open_size, rank_top_by_tracked_open_size,
    rpc_url_from_env, save_fixture, weights_bps, ExposureFilter, RpcClient, Snapshot,
    TraderSnapshot, Weights, PHOENIX_PROGRAM_ID, TRACKED_SYMBOLS,
};

struct Args {
    rpc_url: String,
    price_source: String,
    prices: Option<String>,
    rank: String,
    top: usize,
    filter: ExposureFilter,
    save_fixture: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut rpc_url = None;
    let mut price_source = None;
    let mut prices = None;
    let mut rank = "net-exposure".to_string();
    let mut top = 10usize;
    let mut filter = ExposureFilter::DEMO;
    let mut save_fixture = None;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--price-source" => price_source = Some(value("--price-source")?),
            "--prices" => prices = Some(value("--prices")?),
            "--rank" => rank = value("--rank")?,
            "--top" => top = value("--top")?.parse().map_err(|e| format!("--top: {e}"))?,
            "--min-equity-usd" => {
                let usd: i64 = value("--min-equity-usd")?
                    .parse()
                    .map_err(|e| format!("--min-equity-usd: {e}"))?;
                filter.min_equity_quote_lots = usd
                    .checked_mul(1_000_000)
                    .ok_or("--min-equity-usd is too large")?;
            }
            "--min-net-exposure-bps" => {
                filter.min_net_exposure_bps = value("--min-net-exposure-bps")?
                    .parse()
                    .map_err(|e| format!("--min-net-exposure-bps: {e}"))?;
            }
            "--save-fixture" => save_fixture = Some(PathBuf::from(value("--save-fixture")?)),
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            s => rpc_url = Some(s.to_string()),
        }
    }
    Ok(Args {
        rpc_url: rpc_url.unwrap_or_else(rpc_url_from_env),
        price_source: price_source
            .ok_or("--price-source is required: fixed (with --prices) or phoenix-mark")?,
        prices,
        rank,
        top,
        filter,
        save_fixture,
    })
}

fn usd(quote_lots: i128) -> String {
    let sign = if quote_lots < 0 { "-" } else { "" };
    let abs = quote_lots.unsigned_abs();
    format!(
        "{sign}${}.{:02}",
        abs / 1_000_000,
        (abs % 1_000_000) / 10_000
    )
}

fn resolve_prices(args: &Args, snapshot: &Snapshot) -> Result<[u64; 3], String> {
    match args.price_source.as_str() {
        "fixed" => {
            let text = args
                .prices
                .as_deref()
                .ok_or("--price-source fixed needs --prices SOL,BTC,ETH (scale 1e8)")?;
            let parts: Vec<&str> = text.split(',').collect();
            if parts.len() != 3 {
                return Err(format!("--prices needs 3 values, got {}", parts.len()));
            }
            let mut out = [0u64; 3];
            for (i, p) in parts.iter().enumerate() {
                out[i] = p
                    .trim()
                    .parse()
                    .map_err(|e| format!("--prices {}: {e}", TRACKED_SYMBOLS[i]))?;
            }
            Ok(out)
        }
        "phoenix-mark" => phoenix_mark_prices_1e8(snapshot).map_err(|e| e.to_string()),
        other => Err(format!("unknown --price-source {other}")),
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    println!("rpc: {}", args.rpc_url);
    let rpc = RpcClient::new(args.rpc_url.clone()).map_err(|e| e.to_string())?;
    let raw = fetch_raw(&rpc, &PHOENIX_PROGRAM_ID).map_err(|e| format!("fetch: {e}"))?;
    println!(
        "slot: {} (all accounts from one getMultipleAccounts call)",
        raw.context_slot
    );
    println!("accounts served by RPC:");
    let mut total = 0usize;
    for (name, key, len) in raw.account_sizes() {
        total += len;
        println!("  {name:<24} {key:<44} {len:>10} bytes");
    }
    println!("  {:<24} {:<44} {total:>10} bytes", "TOTAL", "");

    let snapshot = decode_snapshot(&raw).map_err(|e| format!("decode: {e}"))?;
    println!(
        "markets: {} perp, {} spot collateral assets",
        snapshot.markets.len(),
        snapshot.spot_assets.len()
    );
    for symbol in TRACKED_SYMBOLS {
        match snapshot.market_by_symbol(symbol) {
            Some(m) => println!(
                "  {symbol}: asset_id {} base_lot_decimals {} tick_size {} mark_ticks {} (slot {})",
                m.asset_id, m.base_lot_decimals, m.tick_size, m.mark_ticks, m.mark_slot
            ),
            None => println!("  {symbol}: NOT FOUND"),
        }
    }
    println!(
        "active traders (GTI): {} (GTI capacity {}, ATB entries {})",
        snapshot.traders.len(),
        snapshot.gti_capacity,
        snapshot.atb_entries
    );
    let unpriced = snapshot
        .traders
        .iter()
        .filter(|t| !t.unpriced_spot_assets.is_empty())
        .count();
    println!("traders with unpriced spot collateral (valued at 0): {unpriced}");

    let prices = resolve_prices(&args, &snapshot)?;
    println!(
        "prices (1e8, source {}): SOL {} BTC {} ETH {}",
        args.price_source, prices[0], prices[1], prices[2]
    );

    // (trader with authority, weights) in rank order, plus raw trader accounts.
    let mut snapshot = snapshot;
    let (top, trader_accounts): (Vec<(TraderSnapshot, Weights)>, _) = if args.rank == "net-exposure"
    {
        let accounts =
            fetch_candidate_authorities(&rpc, &mut snapshot.traders, prices, args.filter)
                .map_err(|e| format!("authorities: {e}"))?;
        let members = rank_top_by_net_exposure(&snapshot.traders, prices, args.filter, args.top)
            .map_err(|e| e.to_string())?;
        println!(
            "filter: equity >= {}, net exposure >= {} bps, one account per owner; \
                 {} candidate trader accounts read",
            usd(i128::from(args.filter.min_equity_quote_lots)),
            args.filter.min_net_exposure_bps,
            accounts.len()
        );
        let rows = members
            .iter()
            .map(|m| (m.trader.clone(), m.weights))
            .collect();
        (rows, accounts)
    } else {
        let ranked: Vec<&TraderSnapshot> = match args.rank.as_str() {
            "open-size" => rank_top_by_open_size(&snapshot.traders, args.top),
            "tracked-open-size" => rank_top_by_tracked_open_size(&snapshot.traders, args.top),
            "equity" => rank_top_by_equity(&snapshot.traders, args.top),
            other => return Err(format!("unknown --rank {other}")),
        }
        .map_err(|e| e.to_string())?;
        let mut top: Vec<TraderSnapshot> = ranked.into_iter().cloned().collect();
        let accounts =
            fetch_authorities(&rpc, &mut top).map_err(|e| format!("authorities: {e}"))?;
        let rows = top
            .into_iter()
            .map(|t| weights_bps(&t, prices).map(|w| (t, w)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        (rows, accounts)
    };

    println!("\ntop {} by {}:", args.top, args.rank);
    println!(
        "{:>2} {:<44} {:<44} {:>16} {:>16} {:>16}  {:>7} {:>7} {:>7} {:>8}  positions",
        "#",
        "trader",
        "authority",
        "equity",
        "open size",
        "SOL/BTC/ETH size",
        "w SOL",
        "w BTC",
        "w ETH",
        "sum|w|"
    );
    for (i, (t, w)) in top.iter().enumerate() {
        let open = t.open_size_quote_lots().map_err(|e| e.to_string())?;
        let tracked = t
            .tracked_open_size_quote_lots()
            .map_err(|e| e.to_string())?;
        let markets: Vec<String> = t
            .positions
            .iter()
            .map(|p| format!("{}:{}", p.symbol, usd(i128::from(p.notional_quote_lots))))
            .chain(t.spot.iter().filter(|s| s.balance != 0).map(|s| {
                format!(
                    "spot {}:{}",
                    s.symbol,
                    usd(i128::from(s.notional_quote_lots))
                )
            }))
            .collect();
        println!(
            "{:>2} {:<44} {:<44} {:>16} {:>16} {:>16}  {:>7} {:>7} {:>7} {:>8}  {}",
            i + 1,
            t.trader.to_string(),
            t.authority.map(|a| a.to_string()).unwrap_or_default(),
            usd(i128::from(t.equity_quote_lots)),
            usd(i128::from(open)),
            usd(i128::from(tracked)),
            w[0],
            w[1],
            w[2],
            net_exposure_bps(w),
            markets.join(" ")
        );
    }

    if top.is_empty() {
        println!("\nbasket: no members, no basket");
    } else {
        let members: Vec<Weights> = top.iter().map(|(_, w)| *w).collect();
        let basket = index_math::basket_weights(&members).map_err(|e| format!("basket: {e:?}"))?;
        let limited =
            index_math::apply_limit(basket, 0).map_err(|e| format!("apply_limit: {e:?}"))?;
        println!(
            "\nbasket (equal-weight, index_math::basket_weights): SOL {} BTC {} ETH {} bps, sum|w| {} bps",
            basket[0],
            basket[1],
            basket[2],
            net_exposure_bps(&basket)
        );
        println!(
            "after leverage limit at r = 0 (index_math::apply_limit): SOL {} BTC {} ETH {} bps, sum|w| {} bps",
            limited[0],
            limited[1],
            limited[2],
            net_exposure_bps(&limited)
        );
    }

    if let Some(dir) = &args.save_fixture {
        save_fixture(&raw, dir).map_err(|e| e.to_string())?;
        let traders_dir = dir.join("traders");
        std::fs::create_dir_all(&traders_dir).map_err(|e| e.to_string())?;
        for (key, data) in &trader_accounts {
            std::fs::write(traders_dir.join(format!("{key}.bin")), data)
                .map_err(|e| e.to_string())?;
        }
        // One row per saved trader account; authority decoded and PDA-checked.
        let mut csv = String::new();
        for (key, data) in &trader_accounts {
            let authority = authority_from_trader_account(key, data, &PHOENIX_PROGRAM_ID)
                .map_err(|e| e.to_string())?;
            csv.push_str(&format!("{key},{authority}\n"));
        }
        std::fs::write(traders_dir.join("authorities.csv"), csv).map_err(|e| e.to_string())?;
        println!("\nfixture saved to {}", dir.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
