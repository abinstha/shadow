use std::process::ExitCode;

use keeper::chain::{Chain, RpcChain};
use keeper::config::{self, Command, Config, Mode};
use keeper::submit::{ensure_index, Ensured, PhoenixAuthorities, SubmitKeeper, DEMO_INDEX};
use keeper::{
    load_engine, Clock, Keeper, KeeperError, PhoenixSource, RunSummary, Store, SystemClock,
};
use price_feed::{AnySource, PriceSource};

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

async fn run() -> Result<bool, KeeperError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = match config::parse(&args, env)? {
        Command::Help => {
            print!("{}", config::USAGE);
            return Ok(true);
        }
        Command::Run(c) => c,
    };

    // Unknown or misconfigured source: fail at startup. No fallback.
    let prices =
        price_feed::from_lookup(config::price_lookup(env)).map_err(|err| KeeperError::Price {
            source_name: "PRICE_SOURCE",
            err,
        })?;
    // A failing source also fails at startup (PLAN.md).
    let probe = prices.latest().await.map_err(|err| KeeperError::Price {
        source_name: prices.name(),
        err,
    })?;
    // A stale source fails at startup too: every step would reject it.
    keeper::engine::check_fresh(&probe, SystemClock.now()?)?;
    tracing::info!(
        "keeper start mode={:?} db={} price_source={} mainnet_rpc={} round_secs={} \
         round_every_secs={} probe_prices_1e8={:?}",
        cfg.mode,
        cfg.db_path.display(),
        prices.name(),
        cfg.mainnet_rpc,
        cfg.timing.round_secs,
        cfg.timing.every_secs,
        probe.map(|q| q.price_1e8)
    );
    if cfg.mode == Mode::Submit {
        // The RPC client blocks; it runs in block_in_place on a worker thread.
        let task = tokio::spawn(run_submit(cfg, prices));
        return tokio::select! {
            r = task => {
                let sum = r.map_err(|e| KeeperError::Task(format!("submit task: {e}")))??;
                tracing::info!("keeper done: {} steps ok, {} failed", sum.ok, sum.failed);
                Ok(sum.failed == 0)
            }
            r = tokio::signal::ctrl_c() => {
                r.map_err(|e| KeeperError::Task(format!("ctrl-c handler: {e}")))?;
                tracing::info!("keeper stopped by ctrl-c");
                Ok(true)
            }
        };
    }

    let store = Store::open_file(&cfg.db_path, cfg.mode.db_source())?;
    let engine = load_engine(&store, cfg.timing)?;
    for st in &engine.indexes {
        tracing::info!(
            "index {} value={} last_step_ts={} members={} unsettled_rounds={}",
            st.def.id,
            st.account.value,
            st.account.last_step_ts,
            st.members.len(),
            st.rounds.len()
        );
    }
    let mut keeper = Keeper {
        prices,
        traders: PhoenixSource {
            rpc_url: cfg.mainnet_rpc.clone(),
        },
        clock: SystemClock,
        engine,
        store,
    };
    tokio::select! {
        r = keeper.run(cfg.max_steps) => {
            let sum = r?;
            tracing::info!("keeper done: {} steps ok, {} failed", sum.ok, sum.failed);
            Ok(sum.failed == 0)
        }
        r = tokio::signal::ctrl_c() => {
            r.map_err(|e| KeeperError::Task(format!("ctrl-c handler: {e}")))?;
            tracing::info!("keeper stopped by ctrl-c");
            Ok(true)
        }
    }
}

/// `--submit`: check keys against Config and the Feed, create the demo index
/// if missing (only with `KEEPER_LEGACY_INDEX=1`), then step on devnet.
async fn run_submit(cfg: Config, prices: AnySource) -> Result<RunSummary, KeeperError> {
    let url = cfg
        .devnet_rpc
        .clone()
        .ok_or_else(|| KeeperError::Config("--submit without a devnet RPC".into()))?;
    let keeper_path = cfg
        .keypair
        .clone()
        .ok_or_else(|| KeeperError::Config("--submit without KEEPER_KEYPAIR".into()))?;
    let combo_timing = cfg
        .combo_timing
        .ok_or_else(|| KeeperError::Config("--submit without combo timing".into()))?;
    let chain = RpcChain::new(&url, &keeper_path, cfg.admin_keypair.as_deref())?;
    let on_chain = chain.config()?.ok_or_else(|| {
        KeeperError::Chain("Config account missing: run shadow-admin init-config".into())
    })?;
    if on_chain.keeper != chain.keeper_key() {
        return Err(KeeperError::Config(format!(
            "KEEPER_KEYPAIR is {}, but the program keeper is {}",
            chain.keeper_key(),
            on_chain.keeper
        )));
    }
    let feed = chain.feed()?.ok_or_else(|| {
        KeeperError::Chain(
            "Feed account missing: run shadow-admin set-universe (init_feed + set_universe)"
                .into(),
        )
    })?;
    tracing::info!(
        "submit devnet_rpc={url} program={} config={} keeper={} admin={} feed={} \
         universe_len={} epoch={} last_ts={} active_rounds={} combo_round_secs={} \
         combo_every_secs={} legacy_index={}",
        shadow_client::PROGRAM_ID,
        shadow_client::config_pda().0,
        chain.keeper_key(),
        chain
            .admin_key()
            .map_or_else(|| "(not given)".to_string(), |k| k.to_string()),
        shadow_client::feed_pda().0,
        feed.universe_len,
        feed.universe_epoch,
        feed.last_ts,
        feed.active_rounds,
        combo_timing.round_secs,
        combo_timing.every_secs,
        cfg.legacy_index
    );
    let traders = PhoenixSource {
        rpc_url: cfg.mainnet_rpc.clone(),
    };
    let store = Store::open_file(&cfg.db_path, cfg.mode.db_source())?;
    let legacy = if cfg.legacy_index {
        let auth = PhoenixAuthorities {
            rpc_url: cfg.mainnet_rpc.clone(),
        };
        match ensure_index(&prices, &traders, &auth, &chain, DEMO_INDEX).await? {
            Ensured::Exists => tracing::info!(
                "index {} exists at {}; members stay frozen",
                DEMO_INDEX.chain_id,
                shadow_client::index_pda(DEMO_INDEX.chain_id).0
            ),
            Ensured::Created { signature, members } => {
                tracing::info!(
                    "create_index {} \"{}\" confirmed: {signature}",
                    DEMO_INDEX.chain_id,
                    DEMO_INDEX.name
                );
                for (i, m) in members.iter().enumerate() {
                    tracing::info!(
                        "member {} trader={} owner={} equity_usd_1e6={} w={:?} net_exposure_bps={}",
                        i + 1,
                        m.trader,
                        m.owner,
                        m.equity,
                        m.weights,
                        m.net_exposure_bps
                    );
                }
            }
        }
        store.check_ownership_ids(&[DEMO_INDEX.slug])?;
        Some(DEMO_INDEX)
    } else {
        tracing::info!("Index-1 flow off (set KEEPER_LEGACY_INDEX=1 to run it)");
        None
    };
    let mut keeper = SubmitKeeper::new(
        prices,
        traders,
        SystemClock,
        chain,
        store,
        cfg.timing,
        legacy,
        Some(combo_timing),
    );
    keeper.run(cfg.max_steps).await
}

#[tokio::main]
async fn main() -> ExitCode {
    // Unset RUST_LOG means "info"; a set but invalid value is an error.
    let filter = match std::env::var("RUST_LOG") {
        Err(_) => tracing_subscriber::EnvFilter::new("info"),
        Ok(v) => match tracing_subscriber::EnvFilter::try_new(&v) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("keeper: invalid RUST_LOG {v:?}: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    tracing_subscriber::fmt().with_env_filter(filter).init();
    match run().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            tracing::error!("keeper: {e}");
            ExitCode::FAILURE
        }
    }
}
