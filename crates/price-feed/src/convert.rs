//! Exact integer conversions to scale 1e8. No floats anywhere.

use crate::{PriceError, PRICE_SCALE_EXPO};

/// Maximum confidence interval, as a fraction of price: 5 / 1000 = 0.5%.
pub const MAX_CONF_NUM: u128 = 5;
pub const MAX_CONF_DEN: u128 = 1000;

/// Convert a Pyth `(price, conf, expo)` to a price at scale 1e8.
///
/// - `price <= 0` is an error.
/// - `conf > 0.5% of price` is an error (checked on the raw integers, exact).
/// - The conversion is exact: if `expo < -8` and the extra digits are not
///   zero, this returns `Inexact` instead of rounding.
pub fn pyth_to_1e8(
    asset: &'static str,
    price: i64,
    conf: u64,
    expo: i32,
) -> Result<u64, PriceError> {
    if price <= 0 {
        return Err(PriceError::NonPositivePrice { asset, price, expo });
    }
    let p = u128::from(price.unsigned_abs());
    let overflow = || PriceError::Overflow {
        asset,
        value: price.to_string(),
        expo,
    };
    // conf / price > 5 / 1000  <=>  conf * 1000 > price * 5 (both sides fit u128).
    let lhs = u128::from(conf)
        .checked_mul(MAX_CONF_DEN)
        .ok_or_else(overflow)?;
    let rhs = p.checked_mul(MAX_CONF_NUM).ok_or_else(overflow)?;
    if lhs > rhs {
        return Err(PriceError::ConfidenceTooWide {
            asset,
            price,
            conf,
            expo,
        });
    }
    let shift = expo.checked_sub(PRICE_SCALE_EXPO).ok_or_else(overflow)?;
    let scaled = if shift >= 0 {
        let factor = pow10(shift.unsigned_abs()).ok_or_else(overflow)?;
        p.checked_mul(factor).ok_or_else(overflow)?
    } else {
        let inexact = || PriceError::Inexact {
            asset,
            value: price.to_string(),
            expo,
        };
        // price < 2^63 < 10^19, so a divisor >= 10^19 can never divide it exactly.
        let divisor = pow10(shift.unsigned_abs()).ok_or_else(inexact)?;
        if p % divisor != 0 {
            return Err(inexact());
        }
        p / divisor
    };
    u64::try_from(scaled).map_err(|_| overflow())
}

/// Convert a plain decimal string such as `"57.43"` or `"44591"` to scale 1e8.
///
/// Accepted grammar: `DIGITS [ "." DIGITS ]`. Signs, exponents and blanks
/// are rejected. More than 8 fractional digits is accepted only when the
/// extra digits are zero; otherwise `Inexact` (no rounding). Zero is
/// rejected as a non-positive price.
pub fn decimal_to_1e8(asset: &'static str, text: &str) -> Result<u64, PriceError> {
    let parse_err = |why: &str| PriceError::Parse {
        source_name: asset,
        detail: format!("price {text:?}: {why}"),
    };
    let overflow = || PriceError::Overflow {
        asset,
        value: text.to_string(),
        expo: PRICE_SCALE_EXPO,
    };
    let (int_part, frac_part) = match text.split_once('.') {
        Some((i, f)) => (i, f),
        None => (text, ""),
    };
    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(parse_err("integer part must be one or more digits"));
    }
    if text.contains('.') && frac_part.is_empty() {
        return Err(parse_err("fraction part after '.' is empty"));
    }
    if !frac_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(parse_err("fraction part must be digits only"));
    }
    let scale_digits = PRICE_SCALE_EXPO.unsigned_abs() as usize;
    let (kept, extra) = if frac_part.len() > scale_digits {
        frac_part.split_at(scale_digits)
    } else {
        (frac_part, "")
    };
    if extra.bytes().any(|b| b != b'0') {
        return Err(PriceError::Inexact {
            asset,
            value: text.to_string(),
            expo: PRICE_SCALE_EXPO,
        });
    }
    let mut value: u64 = 0;
    for b in int_part.bytes().chain(kept.bytes()) {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(b - b'0')))
            .ok_or_else(overflow)?;
    }
    // Pad the missing fractional digits: "57.43" -> 5743 * 10^6.
    let pad = u32::try_from(scale_digits - kept.len()).map_err(|_| overflow())?;
    let factor = 10u64.checked_pow(pad).ok_or_else(overflow)?;
    let value = value.checked_mul(factor).ok_or_else(overflow)?;
    if value == 0 {
        return Err(PriceError::NonPositivePrice {
            asset,
            price: 0,
            expo: PRICE_SCALE_EXPO,
        });
    }
    Ok(value)
}

fn pow10(exp: u32) -> Option<u128> {
    10u128.checked_pow(exp)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "SOL/USD";

    #[test]
    fn pyth_expo_minus_8_is_identity() {
        assert_eq!(
            pyth_to_1e8(A, 5_744_409_974, 2_122_414, -8).unwrap(),
            5_744_409_974
        );
    }

    #[test]
    fn pyth_scales_up_and_down_exactly() {
        assert_eq!(pyth_to_1e8(A, 5_743, 0, -2).unwrap(), 5_743_000_000);
        assert_eq!(pyth_to_1e8(A, 7, 0, 0).unwrap(), 700_000_000);
        assert_eq!(pyth_to_1e8(A, 2, 0, 3).unwrap(), 200_000_000_000);
        assert_eq!(
            pyth_to_1e8(A, 574_440_997_400, 0, -10).unwrap(),
            5_744_409_974
        );
    }

    #[test]
    fn pyth_rejects_inexact_downscale() {
        let e = pyth_to_1e8(A, 574_440_997_401, 0, -10).unwrap_err();
        assert!(matches!(e, PriceError::Inexact { .. }), "{e}");
        let e = pyth_to_1e8(A, 1, 0, -30).unwrap_err();
        assert!(matches!(e, PriceError::Inexact { .. }), "{e}");
    }

    #[test]
    fn pyth_rejects_overflow() {
        let e = pyth_to_1e8(A, i64::MAX, 0, 0).unwrap_err();
        assert!(matches!(e, PriceError::Overflow { .. }), "{e}");
        let e = pyth_to_1e8(A, 1, 0, 40).unwrap_err();
        assert!(matches!(e, PriceError::Overflow { .. }), "{e}");
    }

    #[test]
    fn pyth_rejects_non_positive() {
        for p in [0, -1, i64::MIN] {
            let e = pyth_to_1e8(A, p, 0, -8).unwrap_err();
            assert!(matches!(e, PriceError::NonPositivePrice { .. }), "{e}");
        }
    }

    #[test]
    fn pyth_confidence_boundary() {
        // Exactly 0.5% is accepted; one unit more is rejected.
        assert_eq!(pyth_to_1e8(A, 1_000_000, 5_000, -8).unwrap(), 1_000_000);
        let e = pyth_to_1e8(A, 1_000_000, 5_001, -8).unwrap_err();
        assert!(matches!(e, PriceError::ConfidenceTooWide { .. }), "{e}");
        assert!(e.to_string().contains("confidence interval too wide"));
        // Max values must not overflow the check.
        let e = pyth_to_1e8(A, 1, u64::MAX, -8).unwrap_err();
        assert!(matches!(e, PriceError::ConfidenceTooWide { .. }), "{e}");
    }

    #[test]
    fn decimal_basic() {
        assert_eq!(decimal_to_1e8(A, "57.43").unwrap(), 5_743_000_000);
        assert_eq!(decimal_to_1e8(A, "44591").unwrap(), 4_459_100_000_000);
        assert_eq!(decimal_to_1e8(A, "1404.02").unwrap(), 140_402_000_000);
        assert_eq!(decimal_to_1e8(A, "0.00000001").unwrap(), 1);
        assert_eq!(decimal_to_1e8(A, "1.123456780000").unwrap(), 112_345_678);
    }

    #[test]
    fn decimal_no_float_error() {
        // As f64 these times 1e8 land just below the integer (e.g. 434999999.99999994).
        assert_eq!(decimal_to_1e8(A, "4.35").unwrap(), 435_000_000);
        assert_eq!(decimal_to_1e8(A, "0.29").unwrap(), 29_000_000);
        assert_eq!(decimal_to_1e8(A, "2.675").unwrap(), 267_500_000);
        assert_eq!(
            decimal_to_1e8(A, "184467440737.09551615").unwrap(),
            u64::MAX
        );
    }

    #[test]
    fn decimal_rejects_bad_input() {
        for t in [
            "", ".5", "5.", "-1", "+1", "1e3", "1.2e-5", " 1", "1,5", "0", "0.0", "1.2.3",
        ] {
            assert!(decimal_to_1e8(A, t).is_err(), "accepted {t:?}");
        }
        let e = decimal_to_1e8(A, "1.123456789").unwrap_err();
        assert!(matches!(e, PriceError::Inexact { .. }), "{e}");
        let e = decimal_to_1e8(A, "184467440737.09551616").unwrap_err();
        assert!(matches!(e, PriceError::Overflow { .. }), "{e}");
    }
}
