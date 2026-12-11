//! Number text: the default form and a radix form, as `Number.prototype`
//! `toString(radix)` needs them.

/// The default text of a number: an integer below 1e21 prints without a
/// fraction, everything else uses Rust's shortest round-trip form.
pub fn fmt_number_pub(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// The text of a number's integer part in `radix` (2 to 36).
pub fn format_radix(n: f64, radix: u32) -> String {
    let mut v = n.trunc() as i64;
    if v == 0 {
        return "0".to_string();
    }
    let neg = v < 0;
    if neg {
        v = -v;
    }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while v > 0 {
        out.push(digits[(v % radix as i64) as usize] as char);
        v /= radix as i64;
    }
    if neg {
        out.push('-');
    }
    out.iter().rev().collect()
}
