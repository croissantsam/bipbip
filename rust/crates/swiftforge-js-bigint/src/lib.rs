//! Arbitrary-precision integers behind the engine's `BigInt` type.
//!
//! A leaf crate: it depends on nothing and nothing in it reads a value, a host
//! or the interpreter. `swiftforge-js` depends on it, the same one-way edge it
//! has to `swiftforge-js-regex` (ADR 0067).
//!
//! The magnitude is a little-endian list of 32-bit limbs with no high zero
//! limb, so two equal values have equal limbs and equality is one comparison.
//! Zero is the empty magnitude with a positive sign, which is the only sign it
//! can carry.

mod arith;
mod bits;
mod text;

use std::cmp::Ordering;

/// Bits in one magnitude limb.
pub const LIMB_BITS: u32 = 32;

/// The largest value this crate builds, in bits. 2^21 bits is 256 KiB, far
/// past any value a page computes; a shift or a power that would pass it
/// answers `None`, and the runtime reports a `RangeError` instead of trying to
/// allocate it.
pub const MAX_BITS: u32 = 1 << 21;

/// An integer of any size.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BigInt {
    neg: bool,
    mag: Vec<u32>,
}

/// A BigInt prints as its decimal digits, the same text `toString()` gives.
impl std::fmt::Display for BigInt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.to_string_radix(10) {
            Some(text) => f.write_str(&text),
            None => Err(std::fmt::Error),
        }
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BigInt {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.neg, other.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_limbs(&self.mag, &other.mag),
            (true, true) => cmp_limbs(&other.mag, &self.mag),
        }
    }
}

/// Compare two magnitudes, without their signs.
pub(crate) fn cmp_limbs(a: &[u32], b: &[u32]) -> Ordering {
    if a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    for (x, y) in a.iter().rev().zip(b.iter().rev()) {
        match x.cmp(y) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// A value from its parts, with the sign and the high zero limbs cleaned up.
pub(crate) fn from_parts(neg: bool, mut mag: Vec<u32>) -> BigInt {
    while mag.last() == Some(&0) {
        mag.pop();
    }
    BigInt {
        neg: neg && !mag.is_empty(),
        mag,
    }
}

impl BigInt {
    /// The value zero.
    pub fn zero() -> BigInt {
        BigInt {
            neg: false,
            mag: Vec::new(),
        }
    }

    /// The value one.
    pub fn one() -> BigInt {
        BigInt {
            neg: false,
            mag: vec![1],
        }
    }

    pub fn from_u64(v: u64) -> BigInt {
        from_parts(false, vec![v as u32, (v >> 32) as u32])
    }

    pub fn from_i64(v: i64) -> BigInt {
        if v < 0 {
            let mag = (v as i128).unsigned_abs() as u64;
            from_parts(true, vec![mag as u32, (mag >> 32) as u32])
        } else {
            BigInt::from_u64(v as u64)
        }
    }

    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }

    pub fn is_negative(&self) -> bool {
        self.neg
    }

    /// `-1`, `0` or `1`, as `signum` answers for a primitive.
    pub fn sign(&self) -> i32 {
        if self.is_zero() {
            0
        } else if self.neg {
            -1
        } else {
            1
        }
    }

    /// The magnitude limbs, little-endian and without a high zero limb.
    pub fn limbs(&self) -> &[u32] {
        &self.mag
    }

    /// The number of bits the magnitude needs; zero for zero.
    pub fn bit_len(&self) -> u32 {
        match self.mag.last() {
            None => 0,
            Some(top) => (self.mag.len() as u32 - 1) * LIMB_BITS + (32 - top.leading_zeros()),
        }
    }

    /// The same value with the other sign.
    pub fn negated(&self) -> BigInt {
        from_parts(!self.neg, self.mag.clone())
    }

    /// The same magnitude, always non-negative.
    pub fn abs(&self) -> BigInt {
        from_parts(false, self.mag.clone())
    }

    /// The magnitude, read as a `u32` when it fits.
    pub(crate) fn magnitude_u32(&self) -> Option<u32> {
        match self.mag.len() {
            0 => Some(0),
            1 => Some(self.mag[0]),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_has_no_limb_and_a_negative_zero_is_zero() {
        assert!(BigInt::zero().is_zero());
        assert_eq!(BigInt::from_i64(0), BigInt::from_i64(-0));
        assert!(BigInt::from_i64(-0).limbs().is_empty());
    }

    #[test]
    fn the_comparison_orders_a_negative_below_a_positive() {
        assert!(BigInt::from_i64(-9) < BigInt::from_i64(-2));
        assert!(BigInt::from_i64(-1) < BigInt::zero());
        assert!(BigInt::from_u64(1 << 40) > BigInt::from_u64(1 << 39));
    }
}
