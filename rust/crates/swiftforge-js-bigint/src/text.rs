//! Parsing, printing and conversion to a floating-point number.

use crate::arith::{div_rem_small, mul_small};
use crate::{from_parts, BigInt, MAX_BITS};

impl BigInt {
    /// Parse the digits of a non-empty `s` in `radix` (2 to 36), with an
    /// optional leading `+` or `-`. `None` for a digit the radix does not
    /// have, an empty string, or a value past the size cap.
    pub fn parse(s: &str, radix: u32) -> Option<BigInt> {
        if !(2..=36).contains(&radix) {
            return None;
        }
        let (neg, digits) = match s.as_bytes().first() {
            Some(b'-') => (true, &s[1..]),
            Some(b'+') => (false, &s[1..]),
            _ => (false, s),
        };
        if digits.is_empty() {
            return None;
        }
        let mut mag: Vec<u32> = Vec::new();
        for c in digits.chars() {
            let d = c.to_digit(radix)?;
            mag = mul_small(&mag, radix);
            let mut carry = d as u64;
            let mut i = 0;
            while carry != 0 {
                if i == mag.len() {
                    mag.push(0);
                }
                let t = mag[i] as u64 + carry;
                mag[i] = t as u32;
                carry = t >> 32;
                i += 1;
            }
        }
        let out = from_parts(neg, mag);
        if out.bit_len() > MAX_BITS {
            return None;
        }
        Some(out)
    }

    /// The value in `radix` (2 to 36), lower case, with a leading `-` when it
    /// is negative. `None` for a radix outside that range.
    pub fn to_string_radix(&self, radix: u32) -> Option<String> {
        if !(2..=36).contains(&radix) {
            return None;
        }
        if self.is_zero() {
            return Some("0".to_string());
        }
        const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        // Divide by the largest power of the radix a `u32` holds, so one pass
        // answers several digits: a decimal digit at a time would divide a
        // wide value once per character.
        let mut chunk = radix;
        let mut chunk_len = 1;
        while let Some(next) = chunk.checked_mul(radix) {
            chunk = next;
            chunk_len += 1;
        }
        let mut mag = self.limbs().to_vec();
        let mut digits = Vec::new();
        let mut parts = Vec::new();
        while !mag.is_empty() {
            let mut block = mag.clone();
            let rem = div_rem_small(&mut block, chunk);
            mag = block;
            parts.push(rem);
        }
        // The most significant block prints without leading zeros.
        let last = parts.len() - 1;
        for (i, block) in parts.iter().enumerate().rev() {
            let mut value = *block;
            let mut buf = [0u8; 40];
            let mut n = 0;
            while value > 0 || n < chunk_len {
                buf[n] = DIGITS[(value % radix) as usize];
                value /= radix;
                n += 1;
                if i == last && value == 0 {
                    break;
                }
            }
            for k in (0..n).rev() {
                digits.push(buf[k]);
            }
        }
        let body = String::from_utf8(digits).ok()?;
        Some(if self.is_negative() {
            format!("-{body}")
        } else {
            body
        })
    }

    /// The value as the nearest `f64`, the conversion `Number(bigint)` makes.
    pub fn to_f64(&self) -> f64 {
        let mut f = 0.0f64;
        for limb in self.limbs().iter().rev() {
            f = f * 4294967296.0 + *limb as f64;
        }
        if self.is_negative() {
            -f
        } else {
            f
        }
    }

    /// The value of an integral `f64`; `None` for a value with a fraction, a
    /// `NaN` or an infinity.
    pub fn from_f64(v: f64) -> Option<BigInt> {
        if !v.is_finite() || v != v.trunc() {
            return None;
        }
        if v == 0.0 {
            return Some(BigInt::zero());
        }
        let neg = v < 0.0;
        let f = v.abs();
        // A finite f64 is `mantissa * 2^exponent` with a 53-bit mantissa; the
        // exponent is negative only below one, and an integral value there is
        // zero, which the branch above already answered.
        let bits = f.to_bits();
        let biased = ((bits >> 52) & 0x7ff) as i32;
        let mantissa = (bits & 0x000f_ffff_ffff_ffff) | 0x0010_0000_0000_0000;
        let exp = biased - 1075;
        let mut out = BigInt::from_u64(mantissa);
        if exp > 0 {
            out = out.shl(exp as u32)?;
        } else if exp < 0 {
            // The value is integral, so only zero bits are dropped.
            out = out.shr((-exp) as u32);
        }
        Some(if neg { out.negated() } else { out })
    }

    /// The value as a `u64` when it fits and is not negative. A
    /// `BigUint64Array` element and a `DataView.getBigUint64` read use it.
    pub fn to_u64(&self) -> Option<u64> {
        if self.neg || self.bit_len() > 64 {
            return None;
        }
        let mut mag: u64 = 0;
        for limb in self.limbs().iter().rev() {
            mag = (mag << 32) | *limb as u64;
        }
        Some(mag)
    }

    /// The value as an `i64` when it fits. A negative value may use all 64
    /// bits of its magnitude: `-2^63` is `i64::MIN`, the one value whose
    /// magnitude does not fit a positive `i64`.
    pub fn to_i64(&self) -> Option<i64> {
        if self.bit_len() > 64 {
            return None;
        }
        let mut mag: u64 = 0;
        for limb in self.limbs().iter().rev() {
            mag = (mag << 32) | *limb as u64;
        }
        if self.is_negative() {
            if mag > 1u64 << 63 {
                return None;
            }
            Some((mag as i128 * -1) as i64)
        } else {
            i64::try_from(mag).ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decimal_string_parses_and_prints_back_the_same_digits() {
        let text = "123456789012345678901234567890123456789";
        let v = BigInt::parse(text, 10).unwrap();
        assert_eq!(v.to_string_radix(10).unwrap(), text);
        assert_eq!(BigInt::parse(&format!("-{text}"), 10).unwrap().to_string_radix(10).unwrap(), format!("-{text}"));
    }

    #[test]
    fn a_radix_above_ten_uses_letters_and_survives_a_round_trip() {
        let v = BigInt::parse("1f", 16).unwrap();
        assert_eq!(v.to_string_radix(10).unwrap(), "31");
        assert_eq!(v.to_string_radix(16).unwrap(), "1f");
        let wide = BigInt::parse("zzzzzzzzzzzzzzzzzzzzz", 36).unwrap();
        assert_eq!(wide.to_string_radix(36).unwrap(), "zzzzzzzzzzzzzzzzzzzzz");
    }

    #[test]
    fn a_digit_the_radix_does_not_have_is_refused() {
        assert!(BigInt::parse("12z", 10).is_none());
        assert!(BigInt::parse("", 10).is_none());
        assert!(BigInt::parse("-", 10).is_none());
        assert!(BigInt::parse("1.5", 10).is_none());
    }

    #[test]
    fn a_number_with_fraction_has_no_bigint_value() {
        assert!(BigInt::from_f64(1.5).is_none());
        assert!(BigInt::from_f64(f64::NAN).is_none());
        assert_eq!(BigInt::from_f64(1e18).unwrap().to_f64(), 1e18);
        assert_eq!(BigInt::from_f64(-2.0).unwrap(), BigInt::from_i64(-2));
    }

    #[test]
    fn the_signed_conversion_holds_i64_min_and_refuses_the_value_below_it() {
        let t = BigInt::parse("9223372036854775808", 10).unwrap();
        assert_eq!(t.negated().to_i64(), Some(i64::MIN));
        assert_eq!(t.to_i64(), None);
        assert_eq!(t.negated().sub(&BigInt::one()).to_i64(), None);
    }

    #[test]
    fn a_unsigned_conversion_refuses_a_negative_and_a_value_past_64_bits() {
        assert_eq!(BigInt::from_u64(u64::MAX).to_u64(), Some(u64::MAX));
        assert_eq!(BigInt::from_i64(-1).to_u64(), None);
        assert_eq!(BigInt::parse("18446744073709551616", 10).unwrap().to_u64(), None);
    }

    #[test]
    fn the_conversion_to_a_number_rounds_a_wide_value() {
        let wide = BigInt::parse("9007199254740993", 10).unwrap();
        assert_eq!(wide.to_f64(), 9007199254740992.0);
    }
}
