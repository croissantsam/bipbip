//! `@supports` condition evaluation.
//!
//! The engine answers a support query from what it actually implements: a
//! declaration is supported when its property is one the engine reads and its
//! value uses only functions the engine understands. A condition may combine
//! them with `not`, `and`, `or` and parentheses, and `selector(...)` asks the
//! selector parser instead.

/// Properties the engine reads from a computed style. A declaration naming any
/// other property is not supported, so `@supports (float: left)` does not apply.
///
/// This is the list behind `docs/standards/css.md`; it is deliberately the set
/// of properties that affect layout or paint, not every name that merely parses.
const SUPPORTED_PROPERTIES: &[&str] = &[
    "align-content",
    "align-items",
    "align-self",
    "animation-delay",
    "animation-duration",
    "animation-name",
    "aspect-ratio",
    "background",
    "background-color",
    "background-image",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "border-width",
    "bottom",
    "box-shadow",
    "box-sizing",
    "clip-path",
    "color",
    "column-gap",
    "content",
    "display",
    "filter",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "gap",
    "grid-column",
    "grid-template-columns",
    "height",
    "justify-content",
    "left",
    "letter-spacing",
    "line-height",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "outline",
    "outline-color",
    "outline-offset",
    "outline-style",
    "outline-width",
    "overflow",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "position",
    "right",
    "row-gap",
    "scroll-snap-align",
    "scroll-snap-type",
    "text-align",
    "text-decoration",
    "text-decoration-line",
    "text-overflow",
    "top",
    "transform",
    "visibility",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
    "word-wrap",
    "overflow-wrap",
    "z-index",
];

/// Functions a value may use. A value naming any other function is unsupported:
/// that is how `(backdrop-filter: blur(4px))` says no — `filter` itself takes
/// `blur()`, `brightness()` and `grayscale()`, but a backdrop filter has no
/// paint path.
const SUPPORTED_FUNCTIONS: &[&str] = &[
    "blur",
    "brightness",
    "calc",
    "clamp",
    "grayscale",
    "var",
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "linear-gradient",
    "radial-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "repeat",
    "minmax",
    "fit-content",
    "url",
    "inset",
];

/// Evaluate an `@supports` condition (the text after the at-rule keyword).
pub fn evaluate(condition: &str) -> bool {
    let s = condition.trim();
    if s.is_empty() {
        return false;
    }
    if let Some(rest) = strip_keyword(s, "not") {
        return !evaluate(rest);
    }
    // `and` binds tighter than `or` in CSS; split `or` first.
    if let Some((left, right)) = split_top_level(s, "or") {
        return evaluate(left) || evaluate(right);
    }
    if let Some((left, right)) = split_top_level(s, "and") {
        return evaluate(left) && evaluate(right);
    }
    if let Some(inner) = parens(s) {
        let inner = inner.trim();
        if let Some((name, value)) = split_declaration(inner) {
            return declaration_supported(name, value);
        }
        return evaluate(inner);
    }
    if let Some(inner) = call_argument(s, "selector") {
        return crate::parser::parse_selector(inner.trim()).is_some();
    }
    false
}

/// `keyword rest` → `rest`, when `s` starts with the keyword as a whole word.
fn strip_keyword<'a>(s: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(keyword)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with('(') {
        Some(rest)
    } else {
        None
    }
}

/// The inside of `( ... )` when the whole string is one balanced group.
fn parens(s: &str) -> Option<&str> {
    let s = s.trim();
    let inner = s.strip_prefix('(')?;
    let mut depth = 1i32;
    for (i, c) in inner.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return if inner[i + 1..].trim().is_empty() {
                        Some(&inner[..i])
                    } else {
                        None
                    };
                }
            }
            _ => {}
        }
    }
    None
}

/// The argument of `name(...)` when the whole string is that call.
fn call_argument<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(name)?;
    let rest = rest.trim_start();
    parens(rest)
}

/// Find `word` at the top level of `s` (outside parentheses) and split on it.
fn split_top_level<'a>(s: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < s.len() {
        let c = bytes[i];
        match c {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && s[i..].starts_with(word) {
            let before_ok = i > 0 && matches!(bytes[i - 1], b' ' | b'\t' | b'\n');
            let end = i + word.len();
            let after_ok = end >= s.len() || matches!(bytes[end], b' ' | b'\t' | b'\n' | b'(');
            if before_ok && after_ok {
                return Some((s[..i].trim(), s[end..].trim()));
            }
        }
        i += 1;
    }
    None
}

/// Split `property: value` at the first top-level colon.
fn split_declaration(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ':' if depth == 0 => return Some((s[..i].trim(), s[i + 1..].trim())),
            _ => {}
        }
    }
    None
}

/// Is `name: value` a declaration the engine honours?
pub fn declaration_supported(name: &str, value: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    // A custom property is always a valid declaration; feature-detecting one is
    // how a page asks "does this engine understand custom properties at all?".
    if name.starts_with("--") {
        return true;
    }
    if !SUPPORTED_PROPERTIES.contains(&name.as_str()) {
        return false;
    }
    // A handful of properties have a closed keyword set; `(display: potato)` is
    // not a support question the engine can answer yes to.
    let keyword = value.to_ascii_lowercase();
    match name.as_str() {
        "display" => matches!(
            keyword.as_str(),
            "block"
                | "inline"
                | "inline-block"
                | "flex"
                | "inline-flex"
                | "grid"
                | "inline-grid"
                | "table"
                | "table-row"
                | "table-cell"
                | "table-row-group"
                | "table-caption"
                | "none"
                | "contents"
        ),
        "position" => matches!(
            keyword.as_str(),
            "static" | "relative" | "absolute" | "fixed" | "sticky"
        ),
        "overflow" => matches!(
            keyword.as_str(),
            "visible" | "hidden" | "clip" | "auto" | "scroll"
        ),
        "visibility" => matches!(keyword.as_str(), "visible" | "hidden" | "collapse"),
        _ => value_functions_supported(value),
    }
}

/// Every function used by `value` must be one the engine implements.
fn value_functions_supported(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'-' || c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i] == b'-' || bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
            {
                i += 1;
            }
            let word = &value[start..i];
            // `word(` is a function call; anything else is a keyword.
            if i < bytes.len() && bytes[i] == b'(' {
                let lowered = word.to_ascii_lowercase();
                if !SUPPORTED_FUNCTIONS.contains(&lowered.as_str()) {
                    return false;
                }
            }
            continue;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_supported_declaration_is_true() {
        assert!(evaluate("(display: grid)"));
        assert!(evaluate("(gap: 1rem)"));
        assert!(evaluate("(color: rgb(1, 2, 3))"));
    }

    #[test]
    fn an_unknown_property_is_false() {
        assert!(!evaluate("(float: left)"));
        assert!(!evaluate("(backdrop-filter: blur(2px))"));
    }

    #[test]
    fn a_custom_property_is_always_a_valid_declaration() {
        assert!(evaluate("(--brand: #fff)"));
    }

    #[test]
    fn an_unknown_value_keyword_is_false_for_a_closed_keyword_property() {
        assert!(!evaluate("(display: potato)"));
        assert!(!evaluate("(position: sticky-ish)"));
    }

    #[test]
    fn booleans_and_parentheses_compose() {
        assert!(evaluate("(display: grid) and (gap: 1rem)"));
        assert!(!evaluate("(display: grid) and (float: left)"));
        assert!(evaluate("(float: left) or (display: grid)"));
        assert!(evaluate("not (float: left)"));
        assert!(evaluate("((display: grid) and (not (float: left)))"));
    }

    #[test]
    fn selector_queries_go_through_the_selector_parser() {
        assert!(evaluate("selector(.a > .b)"));
        assert!(evaluate("selector(:has(> p))"));
        assert!(!evaluate("selector(!!!)"));
    }
}
