//! Checks every instruction builder against the IDL that `anchor build` wrote
//! (`target/idl/shadow.json`): discriminator, account order, signer and writable
//! flags. Also checks the builders cover every IDL instruction.

use std::collections::BTreeMap;

use serde_json::Value;
use shadow_client::*;

fn idl() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/idl/shadow.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

fn pk(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}

fn built() -> BTreeMap<&'static str, Instruction> {
    let (a, b, c, d) = (pk(1), pk(2), pk(3), pk(4));
    BTreeMap::from([
        ("init_config", init_config(&a, &b)),
        ("faucet", faucet(&a, &b, 5)),
        ("create_index", create_index(&a, 7, vec![b, c])),
        ("open_round", open_round(&a, &b, 1_765_000_020, 300)),
        ("deposit", deposit(&a, &b, &c, Side::Fade, 9)),
        ("start_round", start_round(&a, &b)),
        ("post_step", post_step(&a, &b, 60, [1, -2, 3], [4, 5, 6], [7, 8, 9])),
        ("settle_round", settle_round(&a, &b)),
        ("expire_round", expire_round(&a, &b)),
        ("claim", claim(&a, &b, Side::Back, &d)),
        ("pause", pause(&a, true)),
        ("init_feed", init_feed(&a)),
        ("set_universe", set_universe(&a, vec![b, c, d])),
        ("post_feed", post_feed(&a, 60, [1, 2, 3], [4, 5, 6], [[7, -8, 9]; UNIVERSE_MAX])),
        ("open_combo_round", open_combo_round(&a, vec![0, 1, 2, 3, 4], 1_765_000_020, 300)),
        ("deposit_combo", deposit_combo(&a, &b, &c, Side::Back, 9)),
        ("start_combo_round", start_combo_round(&b)),
        ("settle_combo_round", settle_combo_round(&b)),
        ("expire_combo_round", expire_combo_round(&b)),
        ("claim_combo", claim_combo(&a, &b, Side::Fade, &d)),
    ])
}

#[test]
fn builders_cover_every_idl_instruction() {
    let idl = idl();
    let names: Vec<String> = idl["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap().to_string())
        .collect();
    let built: Vec<String> = built().keys().map(|s| s.to_string()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(sorted, built);
}

#[test]
fn builders_match_idl_discriminator_and_accounts() {
    let idl = idl();
    assert_eq!(idl["address"].as_str().unwrap(), PROGRAM_ID.to_string());
    let built = built();
    for i in idl["instructions"].as_array().unwrap() {
        let name = i["name"].as_str().unwrap();
        let ix = &built[name];
        assert_eq!(ix.program_id, PROGRAM_ID);
        let disc: Vec<u8> = i["discriminator"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as u8)
            .collect();
        assert_eq!(&ix.data[..8], &disc[..], "{name} discriminator");
        let accs = i["accounts"].as_array().unwrap();
        assert_eq!(ix.accounts.len(), accs.len(), "{name} account count");
        for (meta, a) in ix.accounts.iter().zip(accs) {
            let an = a["name"].as_str().unwrap();
            assert_eq!(meta.is_signer, a["signer"].as_bool().unwrap_or(false), "{name}.{an} signer");
            assert_eq!(meta.is_writable, a["writable"].as_bool().unwrap_or(false), "{name}.{an} writable");
            if let Some(addr) = a["address"].as_str() {
                assert_eq!(meta.pubkey.to_string(), addr, "{name}.{an} fixed address");
            }
        }
    }
}

/// open_round carries (start_ts: i64, duration_secs: u32) in that order.
#[test]
fn open_round_encodes_duration() {
    let ix = open_round(&pk(1), &pk(2), 1_765_000_020, 300);
    let mut want = ix.data[..8].to_vec();
    want.extend_from_slice(&1_765_000_020i64.to_le_bytes());
    want.extend_from_slice(&300u32.to_le_bytes());
    assert_eq!(ix.data, want);
    let idl = idl();
    let args = idl["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "open_round")
        .unwrap()["args"]
        .clone();
    assert_eq!(args, serde_json::json!([{"name":"start_ts","type":"i64"},{"name":"duration_secs","type":"u32"}]));
}

#[test]
fn pdas_use_program_seeds() {
    let (cfg, _) = config_pda();
    assert_eq!(
        cfg,
        Pubkey::find_program_address(&[b"config"], &PROGRAM_ID).0
    );
    let index = index_pda(1).0;
    assert_eq!(
        round_pda(&index, 600).0,
        Pubkey::find_program_address(&[b"round", index.as_ref(), &600i64.to_le_bytes()], &PROGRAM_ID).0
    );
    assert_ne!(position_pda(&pk(9), &pk(1), Side::Back).0, position_pda(&pk(9), &pk(1), Side::Fade).0);
}

#[test]
fn decoders_round_trip_and_reject_wrong_kind() {
    use anchor_lang::{AccountSerialize, Discriminator};
    let cfg = Config {
        admin: pk(1),
        keeper: pk(2),
        usdc_mint: pk(3),
        vault: pk(4),
        paused: true,
        bump: 254,
    };
    let mut buf = Vec::new();
    cfg.try_serialize(&mut buf).unwrap();
    let back = decode_config(&buf).unwrap();
    assert_eq!((back.admin, back.keeper, back.paused, back.bump), (pk(1), pk(2), true, 254));
    assert!(matches!(decode_round(&buf), Err(ClientError::WrongDiscriminator { .. })));

    let mut ix = IndexAccount::fresh(42, 7);
    ix.members_len = 1;
    ix.members[0] = pk(5);
    let mut data = IndexAccount::DISCRIMINATOR.to_vec();
    data.extend_from_slice(bytemuck::bytes_of(&ix));
    assert_eq!(data.len(), INDEX_ACCOUNT_LEN);
    // Unaligned buffer, as an RPC Vec<u8> slice may be.
    let mut shifted = vec![0u8];
    shifted.extend_from_slice(&data);
    let got = decode_index(&shifted[1..]).unwrap();
    assert_eq!((got.id, got.bump, got.members()), (42, 7, &[pk(5)][..]));
    assert!(matches!(decode_index(&data[..100]), Err(ClientError::TooShort { .. })));
}

#[test]
fn faucet_amount_in_whole_usdc() {
    assert_eq!(usdc_to_base(1_000).unwrap(), 1_000_000_000);
    assert!(usdc_to_base(0).is_err());
    assert!(usdc_to_base(1_001).is_err());
    assert!(usdc_to_base(u64::MAX).is_err());
}

/// Combo argument encodings match the IDL: Vec<u8> members (u32 length prefix),
/// and post_feed's nested weights array in row order.
#[test]
fn combo_args_encode_like_the_idl() {
    let ix = open_combo_round(&pk(1), vec![1, 3, 5, 7, 9], 1_765_000_020, 600);
    let mut want = ix.data[..8].to_vec();
    want.extend_from_slice(&5u32.to_le_bytes());
    want.extend_from_slice(&[1, 3, 5, 7, 9]);
    want.extend_from_slice(&1_765_000_020i64.to_le_bytes());
    want.extend_from_slice(&600u32.to_le_bytes());
    assert_eq!(ix.data, want);
    assert_eq!(ix.accounts[3].pubkey, combo_round_pda(&[1, 3, 5, 7, 9], 1_765_000_020).0);

    let mut w = [[0i32; 3]; UNIVERSE_MAX];
    w[0] = [1, 2, 3];
    w[19] = [-4, -5, -6];
    let ix = post_feed(&pk(2), 120, [10, 20, 30], [40, 50, 60], w);
    assert_eq!(ix.data.len(), 8 + 8 + 24 + 24 + 240);
    assert_eq!(&ix.data[64..76], &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(&ix.data[ix.data.len() - 4..], &(-6i32).to_le_bytes());

    let idl = idl();
    let find = |n: &str| {
        idl["instructions"].as_array().unwrap().iter().find(|i| i["name"] == n).unwrap()["args"].clone()
    };
    assert_eq!(
        find("open_combo_round"),
        serde_json::json!([{"name":"members","type":"bytes"},{"name":"start_ts","type":"i64"},{"name":"duration_secs","type":"u32"}])
    );
    assert_eq!(
        find("post_feed")[3],
        serde_json::json!({"name":"weights","type":{"array":[{"array":["i32",3]},20]}})
    );
}

#[test]
fn combo_pdas_use_program_seeds() {
    assert_eq!(feed_pda().0, Pubkey::find_program_address(&[b"feed"], &PROGRAM_ID).0);
    let m = [0u8, 2, 4, 6, 8];
    let r = combo_round_pda(&m, 600).0;
    assert_eq!(
        r,
        Pubkey::find_program_address(&[b"combo", &m, &600i64.to_le_bytes()], &PROGRAM_ID).0
    );
    assert_ne!(r, combo_round_pda(&[0, 2, 4, 6, 9], 600).0);
    assert_ne!(
        combo_position_pda(&r, &pk(1), Side::Back).0,
        position_pda(&r, &pk(1), Side::Back).0
    );
}

#[test]
fn combo_decoders_round_trip() {
    use anchor_lang::{AccountSerialize, Discriminator};
    let mut feed = Box::new(Feed::fresh(9));
    feed.universe_len = 2;
    feed.universe[1] = pk(7);
    feed.entries[3].ts = 180;
    feed.entries[3].weights[19] = [1, -2, 3];
    let mut data = Feed::DISCRIMINATOR.to_vec();
    data.extend_from_slice(bytemuck::bytes_of(feed.as_ref()));
    assert_eq!(data.len(), FEED_ACCOUNT_LEN);
    assert!(FEED_ACCOUNT_LEN <= 10_240);
    let mut shifted = vec![0u8];
    shifted.extend_from_slice(&data);
    let got = decode_feed(&shifted[1..]).unwrap();
    assert_eq!((got.bump, got.universe(), got.entries[3].weights[19]), (9, &[Pubkey::default(), pk(7)][..], [1, -2, 3]));
    assert!(matches!(decode_feed(&data[..200]), Err(ClientError::TooShort { .. })));
    assert!(matches!(decode_index(&data), Err(ClientError::WrongDiscriminator { .. })));

    let r = ComboRound {
        members: [1, 2, 3, 4, 5, 0, 0, 0, 0, 0],
        members_len: 5,
        universe_epoch: 3,
        opener: pk(4),
        start_ts: 600,
        end_ts: 900,
        end_value: 1,
        back_total: 2,
        fade_total: 3,
        matched_total: 2,
        final_return: -5,
        status: RoundStatus::Live,
        refund_only: false,
        paid_out: 0,
        positions: 2,
        bump: 250,
    };
    let mut buf = Vec::new();
    r.try_serialize(&mut buf).unwrap();
    let back = decode_combo_round(&buf).unwrap();
    assert_eq!((back.members(), back.final_return, back.status), (&[1, 2, 3, 4, 5][..], -5, RoundStatus::Live));
    assert!(matches!(decode_round(&buf), Err(ClientError::WrongDiscriminator { .. })));
    assert!(matches!(decode_combo_position(&buf), Err(ClientError::WrongDiscriminator { .. })));
}
