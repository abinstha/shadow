//! Unit tests for each index-math function.
use index_math::*;

const P: u64 = 100 * 100_000_000; // $100 at 1e8

fn px(pct_times_1e8: i64) -> u64 {
    // price = P * (1 + pct), pct given at 1e8 relative scale (1e6 = 1%)
    u64::try_from(i128::from(P) * (100_000_000 + i128::from(pct_times_1e8)) / 100_000_000).unwrap()
}

#[test]
fn step_return_clips_at_exactly_5_pct() {
    assert_eq!(step_return(P, px(5_000_000)), Ok(50_000_000));
    assert_eq!(step_return(P, px(-5_000_000)), Ok(-50_000_000));
    assert_eq!(step_return(P, px(7_000_000)), Ok(STEP_CLIP));
    assert_eq!(step_return(P, px(-30_000_000)), Ok(-STEP_CLIP));
    assert_eq!(step_return(P, px(4_999_999)), Ok(49_999_990));
    assert_eq!(step_return(P, px(-4_999_999)), Ok(-49_999_990));
    assert_eq!(step_return(P, px(1_000_000)), Ok(10_000_000));
    assert_eq!(step_return(P, P), Ok(0));
    // truncation toward zero: 1/3 of a unit
    assert_eq!(step_return(3, 4), Ok(STEP_CLIP));
    assert_eq!(step_return(300_000_000, 300_000_001), Ok(3));
    assert_eq!(step_return(300_000_001, 300_000_000), Ok(-3));
    assert_eq!(step_return(u64::MAX, u64::MAX), Ok(0));
    assert_eq!(step_return(1, u64::MAX), Ok(STEP_CLIP));
}

#[test]
fn step_return_zero_price_errors() {
    assert_eq!(step_return(0, P), Err(MathError::ZeroPrice));
    assert_eq!(step_return(P, 0), Err(MathError::ZeroPrice));
    assert_eq!(step_return(0, 0), Err(MathError::ZeroPrice));
}

#[test]
fn leverage_limit_2x_at_zero() {
    assert_eq!(leverage_limit_bps(0), Ok(20_000));
    // taper does not bind until (0.2 - r) / (0.05 (1 + r)) < 2, i.e. r > 1/11
    assert_eq!(leverage_limit_bps(90_000_000), Ok(20_000));
    assert_eq!(leverage_limit_bps(-100_000_000), Ok(20_000));
}

#[test]
fn leverage_limit_known_values() {
    // r = +0.10: 0.1 / (0.05 * 1.1) = 1.81818 -> 18181
    assert_eq!(leverage_limit_bps(100_000_000), Ok(18_181));
    // r = -0.15: 0.05 / (0.05 * 0.85) = 1.17647 -> 11764
    assert_eq!(leverage_limit_bps(-150_000_000), Ok(11_764));
    // r = +0.19: 0.01 / (0.05 * 1.19) = 0.168067 -> 1680
    assert_eq!(leverage_limit_bps(190_000_000), Ok(1_680));
}

#[test]
fn leverage_limit_shrinks_to_zero_at_cap() {
    for sign in [1i64, -1] {
        let mut prev = u32::MAX;
        let mut r = 0i64;
        while r <= RETURN_CAP {
            let l = leverage_limit_bps(sign * r).unwrap();
            assert!(l <= MAX_LEVERAGE_BPS);
            assert!(l <= prev, "not monotone at r={}", sign * r);
            prev = l;
            r += 1_000_000;
        }
        // strictly shrinking in the taper zone
        assert!(leverage_limit_bps(sign * 150_000_000).unwrap() > leverage_limit_bps(sign * 180_000_000).unwrap());
        assert!(leverage_limit_bps(sign * 180_000_000).unwrap() > leverage_limit_bps(sign * 199_000_000).unwrap());
        assert!(leverage_limit_bps(sign * 199_000_000).unwrap() > 0);
    }
    for r in [RETURN_CAP, -RETURN_CAP, RETURN_CAP - 1, -(RETURN_CAP - 1), 250_000_000, -999_999_999, -1_000_000_000, -5_000_000_000, i64::MAX, i64::MIN] {
        assert_eq!(leverage_limit_bps(r), Ok(0), "r={r}");
    }
}

#[test]
fn combined_limit_is_min_over_rounds() {
    assert_eq!(combined_limit_bps(&[]), Ok(MAX_LEVERAGE_BPS));
    assert_eq!(combined_limit_bps(&[0]), Ok(20_000));
    assert_eq!(combined_limit_bps(&[0, 100_000_000, -150_000_000]), Ok(11_764));
    assert_eq!(combined_limit_bps(&[0, RETURN_CAP]), Ok(0));
}

#[test]
fn apply_limit_scales_toward_zero() {
    assert_eq!(apply_limit([20_000, 20_000, -10_000], 0), Ok([8_000, 8_000, -4_000]));
    assert_eq!(apply_limit([5_000, -5_000, 0], 0), Ok([5_000, -5_000, 0]));
    assert_eq!(apply_limit([20_000, 0, 0], RETURN_CAP), Ok([0, 0, 0]));
    let w = apply_limit([i32::MAX, i32::MIN, 12_345], 100_000_000).unwrap();
    let gross: u64 = w.iter().map(|x| u64::from(x.unsigned_abs())).sum();
    assert!(gross <= 18_181);
    assert!(w[0] > 0 && w[1] < 0 && w[2] >= 0);
    assert_eq!(scale_to_limit([3, 3, 3], 8), Ok([2, 2, 2]));
    assert_eq!(scale_to_limit([-3, -3, -3], 8), Ok([-2, -2, -2]));
    assert_eq!(apply_combined_limit([20_000, 20_000, 0], &[0, 100_000_000]), Ok([9_090, 9_090, 0]));
}

#[test]
fn step_index_basic() {
    assert_eq!(step_index(INDEX_ONE, [10_000, 0, 0], [50_000_000, 0, 0]), Ok(1_050_000_000));
    assert_eq!(step_index(INDEX_ONE, [20_000, -10_000, 0], [50_000_000, 50_000_000, 7]), Ok(1_050_000_000));
    assert_eq!(step_index(INDEX_ONE, [0; 3], [50_000_000; 3]), Ok(INDEX_ONE));
    // change truncates toward zero: 1e9 * 1bp * 1e-9 = 1e-4 units -> 0
    assert_eq!(step_index(INDEX_ONE, [1, 0, 0], [1, 0, 0]), Ok(INDEX_ONE));
    assert_eq!(step_index(INDEX_ONE, [-1, 0, 0], [1, 0, 0]), Ok(INDEX_ONE));
    assert_eq!(step_index(3, [10_000, 0, 0], [-500_000_000, 0, 0]), Ok(2)); // 3 - 1.5 -> 3 - 1
    // negative index is an error, not a clamp
    assert_eq!(step_index(INDEX_ONE, [30_000, 0, 0], [-500_000_000, 0, 0]), Err(MathError::Overflow));
    assert_eq!(step_index(u64::MAX, [i32::MAX; 3], [i64::MAX; 3]), Err(MathError::Overflow));
}

#[test]
fn round_return_rounds_away_from_zero() {
    assert_eq!(round_return(INDEX_ONE, 1_100_000_000), Ok(100_000_000));
    assert_eq!(round_return(INDEX_ONE, 900_000_000), Ok(-100_000_000));
    assert_eq!(round_return(INDEX_ONE, INDEX_ONE), Ok(0));
    assert_eq!(round_return(3, 4), Ok(333_333_334));
    assert_eq!(round_return(3, 2), Ok(-333_333_334));
    assert_eq!(round_return(3_000_000_000, 3_000_000_001), Ok(1));
    assert_eq!(round_return(3_000_000_000, 2_999_999_999), Ok(-1));
    assert_eq!(round_return(0, 5), Err(MathError::DivByZero));
    assert_eq!(round_return(1, u64::MAX), Err(MathError::Overflow));
}

#[test]
fn payout_basic() {
    let a = 1_000_000u64;
    assert_eq!(payout(a, Side::Back, 0), Ok(a));
    assert_eq!(payout(a, Side::Fade, 0), Ok(a));
    assert_eq!(payout(a, Side::Back, 100_000_000), Ok(1_500_000));
    assert_eq!(payout(a, Side::Fade, 100_000_000), Ok(500_000));
    assert_eq!(payout(a, Side::Back, RETURN_CAP), Ok(2 * a));
    assert_eq!(payout(a, Side::Fade, RETURN_CAP), Ok(0));
    assert_eq!(payout(a, Side::Back, -RETURN_CAP), Ok(0));
    assert_eq!(payout(a, Side::Fade, -RETURN_CAP), Ok(2 * a));
    // saturates beyond the cap (design I)
    assert_eq!(payout(a, Side::Back, i64::MAX), Ok(2 * a));
    assert_eq!(payout(a, Side::Fade, i64::MIN), Ok(2 * a));
    assert_eq!(payout(0, Side::Back, 123), Ok(0));
    assert_eq!(payout(u64::MAX, Side::Back, RETURN_CAP), Err(MathError::Overflow));
    assert_eq!(payout(u64::MAX, Side::Back, 0), Ok(u64::MAX));
}

#[test]
fn payout_back_plus_fade_never_exceeds_2x_stake() {
    let mut s = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    for i in 0..200_000u64 {
        let a = match i % 3 {
            0 => next() % 1_000,
            1 => next() % 10_000_000_000,
            _ => next() % (u64::MAX / 2),
        };
        let r = (next() % 600_000_001) as i64 - 300_000_000;
        let b = payout(a, Side::Back, r).unwrap();
        let f = payout(a, Side::Fade, r).unwrap();
        let two_a = u128::from(a) * 2;
        assert!(u128::from(b) <= two_a && u128::from(f) <= two_a);
        let sum = u128::from(b) + u128::from(f);
        assert!(sum <= two_a, "a={a} r={r} b={b} f={f}");
        assert!(sum + 1 >= two_a, "dust > 1: a={a} r={r} b={b} f={f}");
    }
}

#[test]
fn matched_amount_time_priority() {
    // Back deposits 30, 50, 20 (offsets 0, 30, 80); Fade total 60.
    let (back_total, fade_total) = (100u64, 60u64);
    let matched_total = back_total.min(fade_total);
    assert_eq!(matched_amount(0, 30, matched_total), 30);
    assert_eq!(matched_amount(30, 50, matched_total), 30);
    assert_eq!(matched_amount(80, 20, matched_total), 0);
    // exact boundary
    assert_eq!(matched_amount(60, 10, 60), 0);
    assert_eq!(matched_amount(50, 10, 60), 10);
    assert_eq!(matched_amount(0, 0, 60), 0);
    // empty other side: nothing is matched, everything is refunded
    let fade_total = 0u64;
    let matched_total = back_total.min(fade_total);
    assert_eq!(matched_amount(0, 30, matched_total), 0);
    assert_eq!(matched_amount(30, 70, matched_total), 0);
    // the smaller side is fully matched
    assert_eq!(matched_amount(0, 60, 60), 60);
    assert_eq!(matched_amount(u64::MAX - 1, u64::MAX, u64::MAX), 1);
}

#[test]
fn matched_amounts_sum_to_matched_total() {
    let deposits = [7u64, 0, 13, 1, 40, 2];
    for matched_total in [0u64, 1, 7, 8, 20, 21, 63, 100] {
        let mut offset = 0u64;
        let mut sum = 0u64;
        for d in deposits {
            sum += matched_amount(offset, d, matched_total);
            offset += d;
        }
        assert_eq!(sum, matched_total.min(offset));
    }
}

#[test]
fn basket_weights_average() {
    assert_eq!(basket_weights(&[]), Err(MathError::DivByZero));
    assert_eq!(basket_weights(&[[1, -2, 3]]), Ok([1, -2, 3]));
    assert_eq!(basket_weights(&[[1, -1, 3], [2, -2, 0]]), Ok([1, -1, 1]));
    assert_eq!(basket_weights(&[[20_000, 0, -20_000], [0, 10_000, -10_000]]), Ok([10_000, 5_000, -15_000]));
    assert_eq!(basket_weights(&[[i32::MAX; 3]; 10]), Ok([i32::MAX; 3]));
    assert_eq!(basket_weights(&[[i32::MIN; 3]; 10]), Ok([i32::MIN; 3]));
}

#[test]
fn error_display_has_context() {
    assert!(MathError::ZeroPrice.to_string().contains("price is zero"));
}
