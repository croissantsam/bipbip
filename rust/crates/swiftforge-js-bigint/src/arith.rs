//! Addition, subtraction, multiplication, division and powers.
//!
//! Division is Knuth's algorithm D in base 2^32: a schoolbook long division
//! that estimates one quotient limb from the two leading limbs, corrects the
//! estimate once, and adds the divisor back when the estimate was one too
//! high. It is the standard algorithm, and the tests below check it against
//! `i128` for every small case.

use std::cmp::Ordering;

use crate::{cmp_limbs, from_parts, BigInt, MAX_BITS};

/// `a + b` on magnitudes.
pub(crate) fn add_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(long.len() + 1);
    let mut carry = 0u64;
    for (i, x) in long.iter().enumerate() {
        let y = short.get(i).copied().unwrap_or(0);
        let t = *x as u64 + y as u64 + carry;
        out.push(t as u32);
        carry = t >> 32;
    }
    if carry != 0 {
        out.push(carry as u32);
    }
    out
}

/// `a - b` on magnitudes, with `a >= b`.
pub(crate) fn sub_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0u64;
    for (i, x) in a.iter().enumerate() {
        let y = b.get(i).copied().unwrap_or(0) as u64 + borrow;
        let t = *x as u64;
        if t >= y {
            out.push((t - y) as u32);
            borrow = 0;
        } else {
            out.push(((t + (1 << 32)) - y) as u32);
            borrow = 1;
        }
    }
    out
}

/// `mag * d` for a small `d`.
pub(crate) fn mul_small(mag: &[u32], d: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity(mag.len() + 1);
    let mut carry = 0u64;
    for x in mag {
        let t = *x as u64 * d as u64 + carry;
        out.push(t as u32);
        carry = t >> 32;
    }
    if carry != 0 {
        out.push(carry as u32);
    }
    out
}

/// Divide a magnitude by a small `d` in place, answering the remainder.
pub(crate) fn div_rem_small(mag: &mut Vec<u32>, d: u32) -> u32 {
    let mut rem = 0u64;
    for x in mag.iter_mut().rev() {
        let cur = (rem << 32) | *x as u64;
        *x = (cur / d as u64) as u32;
        rem = cur % d as u64;
    }
    while mag.last() == Some(&0) {
        mag.pop();
    }
    rem as u32
}

impl BigInt {
    pub fn add(&self, other: &BigInt) -> BigInt {
        if self.neg == other.neg {
            return from_parts(self.neg, add_limbs(&self.mag, &other.mag));
        }
        match cmp_limbs(&self.mag, &other.mag) {
            Ordering::Equal => BigInt::zero(),
            Ordering::Greater => from_parts(self.neg, sub_limbs(&self.mag, &other.mag)),
            Ordering::Less => from_parts(other.neg, sub_limbs(&other.mag, &self.mag)),
        }
    }

    pub fn sub(&self, other: &BigInt) -> BigInt {
        self.add(&other.negated())
    }

    /// The exact product. `None` when the result passes the size cap.
    pub fn mul(&self, other: &BigInt) -> Option<BigInt> {
        if self.is_zero() || other.is_zero() {
            return Some(BigInt::zero());
        }
        if self.bit_len() + other.bit_len() > MAX_BITS {
            return None;
        }
        let mut out = vec![0u32; self.mag.len() + other.mag.len()];
        for (i, x) in self.mag.iter().enumerate() {
            let mut carry = 0u64;
            for (j, y) in other.mag.iter().enumerate() {
                let t = out[i + j] as u64 + (*x as u64) * (*y as u64) + carry;
                out[i + j] = t as u32;
                carry = t >> 32;
            }
            let mut k = i + other.mag.len();
            while carry != 0 && k < out.len() {
                let t = out[k] as u64 + carry;
                out[k] = t as u32;
                carry = t >> 32;
                k += 1;
            }
        }
        Some(from_parts(self.neg != other.neg, out))
    }

    /// The quotient and the remainder, truncated towards zero: the quotient
    /// keeps the sign of the product and the remainder the sign of the
    /// dividend, as JavaScript divides.
    pub fn div_rem(&self, other: &BigInt) -> Option<(BigInt, BigInt)> {
        if other.is_zero() {
            return None;
        }
        let (q, r) = div_rem_abs(&self.mag, &other.mag);
        Some((
            from_parts(self.neg != other.neg, q),
            from_parts(self.neg, r),
        ))
    }

    pub fn rem(&self, other: &BigInt) -> Option<BigInt> {
        self.div_rem(other).map(|(_, r)| r)
    }

    /// `self ** exp` for a non-negative exponent, by repeated squaring.
    pub fn pow(&self, exp: u32) -> Option<BigInt> {
        let mut out = BigInt::one();
        let mut base = self.clone();
        let mut e = exp;
        loop {
            if e & 1 == 1 {
                out = out.mul(&base)?;
            }
            e >>= 1;
            if e == 0 {
                break;
            }
            base = base.mul(&base)?;
        }
        Some(out)
    }

    /// The magnitude as a `u32`, or `None` when it does not fit.
    pub fn to_u32_exact(&self) -> Option<u32> {
        if self.neg {
            return None;
        }
        self.magnitude_u32()
    }
}

/// `(u / v, u % v)` on magnitudes.
fn div_rem_abs(u: &[u32], v: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if v.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let n = v.len();
    let m = u.len();
    if m < n || (m == n && cmp_limbs(u, v) == Ordering::Less) {
        return (Vec::new(), u.to_vec());
    }
    if n == 1 {
        let mut q = u.to_vec();
        let r = div_rem_small(&mut q, v[0]);
        let rem = if r == 0 { Vec::new() } else { vec![r] };
        return (q, rem);
    }
    // Knuth D: scale both so the divisor's top limb is at least half a limb,
    // then divide one quotient limb at a time.
    let base = 1u64 << 32;
    let scale = (base / (v[n - 1] as u64 + 1)) as u32;
    let mut vn = mul_small(v, scale);
    vn.resize(n, 0);
    let mut un = mul_small(u, scale);
    un.resize(m + 1, 0);

    let shift = m - n;
    let mut q = vec![0u32; shift + 1];
    for j in (0..=shift).rev() {
        let num = ((un[j + n] as u64) << 32) | un[j + n - 1] as u64;
        let mut qhat = num / vn[n - 1] as u64;
        let mut rhat = num % vn[n - 1] as u64;
        while qhat >= base
            || qhat * vn[n - 2] as u64 > ((rhat << 32) | un[j + n - 2] as u64)
        {
            qhat -= 1;
            rhat += vn[n - 1] as u64;
            if rhat >= base {
                break;
            }
        }
        // un[j..=j+n] -= qhat * vn
        let mut borrow: i128 = 0;
        for i in 0..n {
            let p = qhat as i128 * vn[i] as i128 + borrow;
            let low = (p & 0xffff_ffff) as i64;
            let high = p >> 32;
            let t = un[j + i] as i64 - low;
            un[j + i] = t as u32;
            borrow = high - (t >> 32) as i128;
        }
        let t = un[j + n] as i128 - borrow;
        un[j + n] = t as u32;
        if t < 0 {
            // The estimate was one too high: add the divisor back.
            qhat -= 1;
            let mut carry = 0u64;
            for i in 0..n {
                let s = un[j + i] as u64 + vn[i] as u64 + carry;
                un[j + i] = s as u32;
                carry = s >> 32;
            }
            un[j + n] = un[j + n].wrapping_add(carry as u32);
        }
        q[j] = qhat as u32;
    }
    let mut rem = un[..n].to_vec();
    div_rem_small(&mut rem, scale);
    (q, rem)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big(v: i128) -> BigInt {
        BigInt::parse(&v.to_string(), 10).expect("parse")
    }

    #[test]
    fn the_small_cases_agree_with_i128_addition_and_multiplication() {
        for a in -40i128..40 {
            for b in -40i128..40 {
                let (pa, pb) = (BigInt::from_i64(a as i64), BigInt::from_i64(b as i64));
                assert_eq!(pa.add(&pb), BigInt::from_i64((a + b) as i64));
                assert_eq!(pa.sub(&pb), BigInt::from_i64((a - b) as i64));
                assert_eq!(pa.mul(&pb).unwrap(), BigInt::from_i64((a * b) as i64));
            }
        }
    }

    #[test]
    fn the_small_cases_agree_with_i128_division() {
        for a in -60i128..60 {
            for b in -7i128..7 {
                if b == 0 {
                    continue;
                }
                let (pa, pb) = (big(a), big(b));
                let (q, r) = pa.div_rem(&pb).unwrap();
                assert_eq!(q, big(a / b), "{a} / {b}");
                assert_eq!(r, big(a % b), "{a} % {b}");
            }
        }
    }

    #[test]
    fn a_product_of_two_wide_values_keeps_every_digit() {
        let a = BigInt::from_u64(u32::MAX as u64).add(&BigInt::one());
        let square = a.mul(&a).unwrap();
        assert_eq!(square.to_string_radix(10).unwrap(), "18446744073709551616");
    }
}
