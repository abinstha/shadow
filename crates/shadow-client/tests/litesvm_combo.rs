//! Runs the built program (`target/deploy/shadow.so`, from `anchor build`) in
//! LiteSVM: a full 20-step, 10-member combo round with real instruction data.
//! Checks the on-chain settle equals the host replay, claims conserve deposits,
//! and prints compute units. Ignored by default (see the `#[ignore]` reason):
//! LiteSVM 0.10 (the newest that fits this workspace's Solana 3.x crates) does not
//! load the default `--arch v3` build.

use litesvm::LiteSVM;
use shadow_client::*;
use solana_clock::Clock;
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;

const T0: i64 = 1_765_000_020; // step-aligned
const P: u64 = 100 * 100_000_000;

struct Env {
    svm: LiteSVM,
}

impl Env {
    fn set_time(&mut self, ts: i64) {
        let mut c: Clock = self.svm.get_sysvar();
        c.unix_timestamp = ts;
        self.svm.set_sysvar(&c);
    }

    /// Sends one transaction; returns compute units consumed or the logs on failure.
    fn send(&mut self, ixs: &[Instruction], payer: &Keypair, others: &[&Keypair]) -> core::result::Result<u64, String> {
        self.svm.expire_blockhash();
        let mut signers: Vec<&Keypair> = vec![payer];
        signers.extend_from_slice(others);
        let tx = Transaction::new_signed_with_payer(
            ixs,
            Some(&payer.pubkey()),
            &signers,
            self.svm.latest_blockhash(),
        );
        match self.svm.send_transaction(tx) {
            Ok(meta) => Ok(meta.compute_units_consumed),
            Err(e) => Err(format!("{:?}\n{}", e.err, e.meta.logs.join("\n"))),
        }
    }

    fn ok(&mut self, what: &str, ixs: &[Instruction], payer: &Keypair, others: &[&Keypair]) -> u64 {
        self.send(ixs, payer, others).unwrap_or_else(|e| panic!("{what} failed: {e}"))
    }

    fn data(&self, key: &Pubkey) -> Vec<u8> {
        self.svm.get_account(key).map(|a| a.data).unwrap_or_default()
    }

    fn usdc(&self, owner: &Pubkey) -> u64 {
        let d = self.data(&usdc_ata(owner));
        // SPL token account: amount at bytes 64..72.
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    }
}

/// `SHADOW_SO` overrides the program path (e.g. an `--arch v1` build: LiteSVM 0.10
/// rejects the default SBPF v3 build, see README).
fn so_path() -> String {
    std::env::var("SHADOW_SO").unwrap_or_else(|_| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/deploy/shadow.so").to_string()
    })
}

fn weights_at(ts: i64) -> [[i32; 3]; UNIVERSE_MAX] {
    let mut w = [[0i32; 3]; UNIVERSE_MAX];
    for (i, row) in w.iter_mut().enumerate() {
        let k = ((ts / 60) as i32 + i as i32) % 7 - 3; // -3..=3
        *row = [k * 4_000, -k * 2_500, (i as i32 - 10) * 900];
    }
    w
}

fn prices_at(ts: i64) -> [u64; 3] {
    let k = ((ts - T0 + 600) / 60) as u64; // ts >= T0 - 600 in this test
    [P + k * 37_000_000, 900 * P - k * 11 * P / 10, 30 * P + (k % 5) * 900_000_000]
}

#[test]
#[ignore = "LiteSVM 0.10 rejects the default SBPF v3 build (InvalidAccountData); run with an --arch v1 build: SHADOW_SO=<path> cargo test -p shadow-client --test litesvm_combo -- --ignored --nocapture"]
fn twenty_step_ten_member_round_on_the_built_program() {
    let mut env = Env { svm: LiteSVM::new() };
    env.svm
        .add_program_from_file(PROGRAM_ID, so_path())
        .unwrap_or_else(|e| panic!("load {} (run anchor build first): {e:?}", so_path()));
    let admin = Keypair::new();
    let keeper = Keypair::new();
    let alice = Keypair::new();
    let bob = Keypair::new();
    for k in [&admin, &keeper, &alice, &bob] {
        env.svm.airdrop(&k.pubkey(), 10_000_000_000).unwrap();
    }
    env.set_time(T0 - 600);

    env.ok("init_config", &[init_config(&admin.pubkey(), &keeper.pubkey())], &admin, &[]);
    let cu_init_feed = env.ok("init_feed", &[init_feed(&admin.pubkey())], &admin, &[]);
    assert_eq!(env.data(&feed_pda().0).len(), FEED_ACCOUNT_LEN);
    let universe: Vec<Pubkey> = (0..UNIVERSE_MAX).map(|_| Pubkey::new_unique()).collect();
    // Keeper cannot set the universe.
    assert!(env.send(&[set_universe(&keeper.pubkey(), universe.clone())], &keeper, &[]).is_err());
    let cu_set_universe =
        env.ok("set_universe", &[set_universe(&admin.pubkey(), universe.clone())], &admin, &[]);

    for (who, amt) in [(&alice, 700u64), (&bob, 500u64)] {
        let o = who.pubkey();
        env.ok(
            "faucet",
            &[create_usdc_ata_idempotent(&o, &o), faucet(&o, &usdc_ata(&o), amt * USDC_ONE)],
            who,
            &[],
        );
    }

    // 10 members, 20-step round.
    let members: Vec<u8> = vec![0, 2, 3, 5, 8, 11, 13, 16, 18, 19];
    let start = T0;
    let duration = 1_200u32;
    let end = start + i64::from(duration);
    let round = combo_round_pda(&members, start).0;
    env.set_time(T0 - 300);
    let cu_open = env.ok(
        "open_combo_round",
        &[open_combo_round(&alice.pubkey(), members.clone(), start, duration)],
        &alice,
        &[],
    );
    // Unsorted members are rejected on chain.
    let bad = vec![2u8, 0, 3, 5, 8];
    assert!(env.send(&[open_combo_round(&alice.pubkey(), bad, start, duration)], &alice, &[]).is_err());

    let cu_deposit = env.ok(
        "deposit_combo",
        &[deposit_combo(&alice.pubkey(), &round, &usdc_ata(&alice.pubkey()), Side::Back, 700 * USDC_ONE)],
        &alice,
        &[],
    );
    env.ok(
        "deposit_combo",
        &[deposit_combo(&bob.pubkey(), &round, &usdc_ata(&bob.pubkey()), Side::Fade, 500 * USDC_ONE)],
        &bob,
        &[],
    );

    // Feed from start - 3 steps to end.
    let mut cu_post_max = 0u64;
    let mut ts = start - 180;
    while ts <= end {
        env.set_time(ts + 5);
        let ix = post_feed(&keeper.pubkey(), ts, prices_at(ts), [ts; 3], weights_at(ts));
        cu_post_max = cu_post_max.max(env.ok("post_feed", &[ix], &keeper, &[]));
        if ts == start {
            // Deposits are closed at start_ts.
            assert!(env
                .send(
                    &[deposit_combo(&bob.pubkey(), &round, &usdc_ata(&bob.pubkey()), Side::Back, USDC_ONE)],
                    &bob,
                    &[],
                )
                .is_err());
            env.ok("start_combo_round", &[start_combo_round(&round)], &keeper, &[]);
        }
        ts += 60;
    }

    let cu_settle = env.ok("settle_combo_round", &[settle_combo_round(&round)], &keeper, &[]);
    let r = decode_combo_round(&env.data(&round)).unwrap();
    assert_eq!(r.status, RoundStatus::Settled);
    // On-chain settle equals the host replay of the same feed.
    let feed = decode_feed(&env.data(&feed_pda().0)).unwrap();
    let host = shadow::combo::replay(&feed, &members, start, end, |_, _| {}).unwrap();
    assert_eq!((r.end_value, r.final_return), (host.value, host.final_return));
    assert_eq!(host.steps, 20);
    assert_ne!(r.final_return, 0, "the path should move the basket");
    assert_eq!(feed.active_rounds, 0);

    let cu_claim = env.ok(
        "claim_combo",
        &[claim_combo(&alice.pubkey(), &round, Side::Back, &usdc_ata(&alice.pubkey()))],
        &alice,
        &[],
    );
    env.ok(
        "claim_combo",
        &[claim_combo(&bob.pubkey(), &round, Side::Fade, &usdc_ata(&bob.pubkey()))],
        &bob,
        &[],
    );
    let total = env.usdc(&alice.pubkey()) + env.usdc(&bob.pubkey());
    assert!(total <= 1_200 * USDC_ONE && total >= 1_200 * USDC_ONE - 2, "total {total}");
    // Second claim fails.
    assert!(env
        .send(&[claim_combo(&alice.pubkey(), &round, Side::Back, &usdc_ata(&alice.pubkey()))], &alice, &[])
        .is_err());

    println!("CU init_feed           {cu_init_feed}");
    println!("CU set_universe (20)   {cu_set_universe}");
    println!("CU open_combo_round    {cu_open}");
    println!("CU deposit_combo       {cu_deposit}");
    println!("CU post_feed (max)     {cu_post_max}");
    println!("CU settle_combo_round  {cu_settle}  (20 steps, 10 members)");
    println!("CU claim_combo         {cu_claim}");
    println!("final_return {} end_value {}", r.final_return, r.end_value);
    // Fits the default 200,000 CU per-instruction budget with room to spare.
    assert!(cu_settle < 200_000, "settle used {cu_settle} CU");
}
