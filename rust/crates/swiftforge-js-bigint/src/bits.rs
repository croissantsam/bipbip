//! Bit operations: shifts, the three bitwise operators, and `asIntN`/`asUintN`.
//!
//! JavaScript defines these on the infinite two's-complement form of the
//! value, so a negative operand is converted to that form, the operation runs
//! on the limbs, and the answer is read back. `>>` is arithmetic (it rounds a
//! negative value down, towards minus infinity), because that is what a
//! two's-complement shift does.

use crate::{from_parts, BigInt, LIMB_BITS, MAX_BITS};

impl BigInt {
    /// Shift left, which multiplies by a power of two. `None` past the size
    /// cap.
    pub fn shl(&self, bits: u32) -> Option<BigInt> {
        if self.is_zero() || bits == 0 {
            return Some(self.clone());
        }
        if self.bit_len().saturating_add(bits) > MAX_BITS {
            return None;
        }
        let limb = (bits / LIMB_BITS) as usize;
        let shift = bits % LIMB_BITS;
        let mut mag = vec![0u32; limb];
        mag.extend_from_slice(&self.mag);
        if shift > 0 {
            let mut carry = 0u32;
            for x in mag.iter_mut().skip(limb) {
                let t = (*x << shift) | carry;
                carry = *x >> (LIMB_BITS - shift);
                *x = t;
            }
            if carry != 0 {
                mag.push(carry);
            }
        }
        Some(from_parts(self.neg, mag))
    }

    /// Shift right, keeping the sign: a negative value rounds down, so
    /// `-3 >> 1` is `-2` and not `-1`.
    pub fn shr(&self, bits: u32) -> BigInt {
        if self.is_zero() {
            return BigInt::zero();
        }
        if bits == 0 {
            return self.clone();
        }
        if bits >= self.bit_len() {
            return if self.neg {
                BigInt::from_i64(-1)
            } else {
                BigInt::zero()
            };
        }
        let limb = (bits / LIMB_BITS) as usize;
        let shift = bits % LIMB_BITS;
        // Bits shifted out of the low end are what a negative value rounds
        // down for.
        let mut lost = self.mag[..limb].iter().any(|x| *x != 0);
        let mut mag: Vec<u32> = self.mag[limb..].to_vec();
        if shift > 0 {
            let mask = (1u32 << shift) - 1;
            let mut carry = 0u32;
            for x in mag.iter_mut() {
                let low = *x & mask;
                *x = (*x >> shift) | (carry << (LIMB_BITS - shift));
                carry = low;
            }
            lost |= carry != 0;
        }
        let mut out = from_parts(false, mag);
        if self.neg {
            if lost {
                out = out.add(&BigInt::one());
            }
            out = out.negated();
        }
        out
    }

    /// `&` on the two's-complement forms.
    pub fn bit_and(&self, other: &BigInt) -> BigInt {
        combine(self, other, |a, b| a & b)
    }

    /// `|` on the two's-complement forms.
    pub fn bit_or(&self, other: &BigInt) -> BigInt {
        combine(self, other, |a, b| a | b)
    }

    /// `^` on the two's-complement forms.
    pub fn bit_xor(&self, other: &BigInt) -> BigInt {
        combine(self, other, |a, b| a ^ b)
    }

    /// `~v`, which is `-(v + 1)` on the two's-complement form.
    pub fn bit_not(&self) -> BigInt {
        let len = self.mag.len() + 1;
        let tw = self.twos(len);
        let flipped: Vec<u32> = tw.iter().map(|x| !x).collect();
        from_twos(&flipped)
    }

    /// `BigInt.asUintN(bits, v)`: the low `bits` bits, read unsigned.
    pub fn as_uint_n(&self, bits: u32) -> BigInt {
        if bits == 0 {
            return BigInt::zero();
        }
        let len = ((bits + LIMB_BITS - 1) / LIMB_BITS) as usize;
        let mut tw = self.twos(len);
        mask_top(&mut tw, bits);
        from_parts(false, tw)
    }

    /// `BigInt.asIntN(bits, v)`: the low `bits` bits, read signed.
    pub fn as_int_n(&self, bits: u32) -> BigInt {
        if bits == 0 {
            return BigInt::zero();
        }
        let len = ((bits + LIMB_BITS - 1) / LIMB_BITS) as usize;
        let mut tw = self.twos(len);
        mask_top(&mut tw, bits);
        sign_extend(&mut tw, bits);
        from_twos(&tw)
    }

    /// The two's-complement form in `len` limbs.
    fn twos(&self, len: usize) -> Vec<u32> {
        let mut v = self.mag.clone();
        v.resize(len, 0);
        if self.neg {
            for x in v.iter_mut() {
                *x = !*x;
            }
            let mut carry = 1u64;
            for x in v.iter_mut() {
                let t = *x as u64 + carry;
                *x = t as u32;
                carry = t >> 32;
            }
        }
        v
    }
}

/// Read a two's-complement limb list as a signed value.
fn from_twos(v: &[u32]) -> BigInt {
    let neg = v.last().is_some_and(|x| x & 0x8000_0000 != 0);
    let mut mag = v.to_vec();
    if neg {
        for x in mag.iter_mut() {
            *x = !*x;
        }
        let mut carry = 1u64;
        for x in mag.iter_mut() {
            let t = *x as u64 + carry;
            *x = t as u32;
            carry = t >> 32;
        }
    }
    from_parts(neg, mag)
}

fn combine(a: &BigInt, b: &BigInt, op: impl Fn(u32, u32) -> u32) -> BigInt {
    let len = a.limbs().len().max(b.limbs().len()) + 1;
    let ta = a.twos(len);
    let tb = b.twos(len);
    let out: Vec<u32> = ta.iter().zip(tb.iter()).map(|(x, y)| op(*x, *y)).collect();
    from_twos(&out)
}

/// Keep only the low `bits` bits of a limb list.
fn mask_top(v: &mut [u32], bits: u32) {
    let used = bits % LIMB_BITS;
    if used != 0 {
        if let Some(top) = v.last_mut() {
            *top &= (1u32 << used) - 1;
        }
    }
}

/// Copy bit `bits - 1` into every higher bit, so a full limb carries the sign
/// the caller asked for.
fn sign_extend(v: &mut [u32], bits: u32) {
    let used = bits % LIMB_BITS;
    if used == 0 {
        return;
    }
    if let Some(top) = v.last_mut() {
        if *top & (1u32 << (used - 1)) != 0 {
            *top |= !((1u32 << used) - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_moves_bits_across_a_limb_boundary() {
        let v = BigInt::from_u64(1);
        let shifted = v.shl(40).unwrap();
        assert_eq!(shifted.to_string_radix(10).unwrap(), "1099511627776");
    }

    #[test]
    fn a_negative_shift_right_rounds_down() {
        assert_eq!(BigInt::from_i64(-3).shr(1).to_string_radix(10).unwrap(), "-2");
        assert_eq!(BigInt::from_i64(-4).shr(1).to_string_radix(10).unwrap(), "-2");
        assert_eq!(BigInt::from_i64(3).shr(1).to_string_radix(10).unwrap(), "1");
    }

    #[test]
    fn a_bitwise_operation_reads_a_negative_value_as_twos_complement() {
        // -1 is all ones, so `&` keeps the other operand and `|` keeps -1.
        assert_eq!(
            BigInt::from_i64(-1).bit_and(&BigInt::from_i64(5)),
            BigInt::from_i64(5)
        );
        assert_eq!(
            BigInt::from_i64(-1).bit_or(&BigInt::from_i64(5)),
            BigInt::from_i64(-1)
        );
        assert_eq!(
            BigInt::from_i64(-5).bit_and(&BigInt::from_i64(3)),
            BigInt::from_i64(3)
        );
        assert_eq!(BigInt::from_u64(5).bit_not(), BigInt::from_i64(-6));
    }

    #[test]
    fn as_uint_n_and_as_int_n_wrap_the_value_into_their_width() {
        let v = BigInt::from_i64(-1);
        assert_eq!(v.as_uint_n(8), BigInt::from_i64(255));
        assert_eq!(v.as_int_n(8), BigInt::from_i64(-1));
        assert_eq!(BigInt::from_i64(255).as_int_n(8), BigInt::from_i64(-1));
        assert_eq!(BigInt::from_i64(256).as_uint_n(8), BigInt::zero());
        assert_eq!(BigInt::from_i64(5).as_int_n(0), BigInt::zero());
    }
}
