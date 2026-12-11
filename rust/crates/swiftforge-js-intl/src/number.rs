//! Number formatting for `Intl.NumberFormat`.

/// The resolved options of one `Intl.NumberFormat`.
#[derive(Clone)]
pub struct NumberSpec {
    pub locale: String,
    pub style: String,
    pub currency: String,
    pub grouping: bool,
    pub min_int: usize,
    pub min_frac: usize,
    pub max_frac: usize,
}

pub fn format_number(n: f64, spec: &NumberSpec) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n.is_infinite() {
        return if n > 0.0 { "∞" } else { "-∞" }.to_string();
    }
    let value = if spec.style == "percent" {
        n * 100.0
    } else {
        n
    };
    let negative = value < 0.0;
    let mut body = format!("{:.*}", spec.max_frac, value.abs());
    // Drop the fraction digits that only padding produced, down to the minimum.
    if spec.max_frac > spec.min_frac {
        if let Some(dot) = body.find('.') {
            let mut frac = body[dot + 1..].to_string();
            while frac.len() > spec.min_frac && frac.ends_with('0') {
                frac.pop();
            }
            body.truncate(dot);
            if !frac.is_empty() {
                body.push('.');
                body.push_str(&frac);
            }
        }
    }
    let (int_part, frac_part) = match body.find('.') {
        Some(dot) => (body[..dot].to_string(), body[dot + 1..].to_string()),
        None => (body, String::new()),
    };
    let mut int_part = int_part;
    while int_part.len() < spec.min_int {
        int_part.insert(0, '0');
    }
    let mut out = if spec.grouping {
        group_thousands(&int_part)
    } else {
        int_part
    };
    if !frac_part.is_empty() {
        out.push('.');
        out.push_str(&frac_part);
    }
    if spec.style == "percent" {
        out.push('%');
    } else if spec.style == "currency" {
        out = format!("{}{}", currency_symbol(&spec.currency), out);
    }
    if negative {
        out.insert(0, '-');
    }
    out
}

/// `en-US` grouping: a comma every three integer digits.
fn group_thousands(digits: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn currency_symbol(code: &str) -> String {
    match code {
        "USD" => "$".to_string(),
        "EUR" => "€".to_string(),
        "GBP" => "£".to_string(),
        "JPY" => "¥".to_string(),
        // No locale data: an unknown code is shown as the code itself.
        other => format!("{} ", other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(style: &str, currency: &str, min_frac: usize, max_frac: usize) -> NumberSpec {
        NumberSpec {
            locale: "en".to_string(),
            style: style.to_string(),
            currency: currency.to_string(),
            grouping: true,
            min_int: 1,
            min_frac,
            max_frac,
        }
    }

    /// Why: the max-fraction digits pad, then trailing zeros are dropped only
    /// down to the minimum, which is the pair of options a page sets together.
    #[test]
    fn fraction_digits_pad_then_trim_to_the_minimum() {
        assert_eq!(format_number(1.5, &spec("decimal", "", 0, 3)), "1.5");
        assert_eq!(format_number(1.5, &spec("decimal", "", 2, 3)), "1.50");
        assert_eq!(format_number(1234.5, &spec("decimal", "", 0, 1)), "1,234.5");
    }

    /// Why: a currency's minor-unit default is zero for the currencies that
    /// have none, and the symbol leads the grouped number.
    #[test]
    fn currency_uses_its_symbol_and_minor_unit() {
        assert_eq!(
            format_number(1234.5, &spec("currency", "USD", 2, 2)),
            "$1,234.50"
        );
        assert_eq!(
            format_number(1234.0, &spec("currency", "JPY", 0, 0)),
            "¥1,234"
        );
    }
}
