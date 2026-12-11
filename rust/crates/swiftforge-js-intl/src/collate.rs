//! String collation for `Intl.Collator`.

/// Compare two strings the way `compare` does: fold according to
/// `sensitivity`, then compare by code units or, with `numeric`, digit run by
/// digit run.
pub fn collate(
    a: &str,
    b: &str,
    sensitivity: &str,
    numeric: bool,
    ignore_punctuation: bool,
) -> i32 {
    let clean = |s: &str| -> String {
        let folded = fold_for_collation(s, sensitivity);
        if ignore_punctuation {
            folded
                .chars()
                .filter(|c| !c.is_ascii_punctuation() && !c.is_whitespace())
                .collect()
        } else {
            folded
        }
    };
    let (x, y) = (clean(a), clean(b));
    let ord = if numeric {
        numeric_cmp(&x, &y)
    } else {
        x.cmp(&y)
    };
    match ord {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `sensitivity` decides what is ignored: `base` folds case and accents,
/// `accent` folds case, `case` folds accents, `variant` folds nothing.
fn fold_for_collation(s: &str, sensitivity: &str) -> String {
    let case_insensitive = matches!(sensitivity, "base" | "accent");
    let accent_insensitive = matches!(sensitivity, "base" | "case");
    s.chars()
        .map(|c| {
            let c = if case_insensitive {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                c
            };
            if accent_insensitive {
                deaccent(c)
            } else {
                c
            }
        })
        .collect()
}

/// Fold the accented Latin letters that carry a plain ASCII base.
fn deaccent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'ç' | 'Ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ñ' | 'Ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => 'y',
        'š' | 'Š' => 's',
        'ž' | 'Ž' => 'z',
        'ł' | 'Ł' => 'l',
        _ => c,
    }
}

/// Compare strings treating each run of digits as a number, so `file2` sorts
/// before `file10` while `a1` and `a01` are equal.
fn numeric_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, run)) if *d == digit => run.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    fn digits_cmp(a: &str, b: &str) -> std::cmp::Ordering {
        // Leading zeros carry no value; after trimming, a longer run is bigger.
        let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
        a.len().cmp(&b.len()).then_with(|| a.cmp(b))
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(cb.iter()) {
        let ord = if x.0 && y.0 {
            digits_cmp(&x.1, &y.1)
        } else {
            x.1.cmp(&y.1)
        };
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    ca.len().cmp(&cb.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why: `numeric` is the option a page sorts file names with, and the
    /// digit-run comparison is what makes it differ from a code-unit sort.
    #[test]
    fn numeric_order_reads_digit_runs_as_numbers() {
        assert_eq!(collate("file2", "file10", "variant", true, false), -1);
        assert_eq!(collate("a01", "a1", "variant", true, false), 0);
        assert_eq!(collate("file10", "file2", "variant", false, false), -1);
    }

    /// Why: `base` folds case and accents together; `variant` folds nothing.
    #[test]
    fn sensitivity_decides_what_is_folded() {
        assert_eq!(collate("É", "e", "base", false, false), 0);
        assert_eq!(collate("É", "e", "variant", false, false), 1);
    }
}
