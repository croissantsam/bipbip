//! Selector text into the [`Selector`] the matcher reads.
//!
//! `parser.rs` reads rules; this module reads the one part of a rule that is not
//! a declaration: the selector prelude before its `{`.

use crate::selector::{AttrOp, AttrSelector, Combinator, Compound, Selector};

/// Parse a comma-separated selector list into selectors.
///
/// Commas inside a functional pseudo-class (`:is(a, b)`) or an attribute
/// selector belong to that argument, not to the list.
pub(crate) fn parse_selector_list(text: &str) -> Vec<Selector> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => parts.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    parts.push(current);
    parts
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .filter_map(parse_selector)
        .collect()
}

pub fn parse_selector(text: &str) -> Option<Selector> {
    let mut compounds: Vec<Compound> = Vec::new();
    let mut combinators: Vec<Combinator> = Vec::new();
    let mut current = String::new();
    let mut pending: Option<Combinator> = None;
    let mut chars = text.chars().peekable();

    // skip leading whitespace
    while matches!(chars.peek(), Some(c) if c.is_whitespace()) {
        chars.next();
    }

    loop {
        // Read a compound until whitespace or a combinator. Parentheses and
        // brackets are part of the compound: `:is(.a .b)` and `[a~='x y']` keep
        // their spaces and their `~`.
        let mut depth = 0i32;
        while let Some(&c) = chars.peek() {
            if depth == 0 && (c.is_whitespace() || c == '>' || c == '+' || c == '~') {
                break;
            }
            if c == '\\' {
                current.push(chars.next().unwrap());
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                continue;
            }
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => {}
            }
            current.push(chars.next().unwrap());
        }
        let trimmed = current.trim();
        if !trimmed.is_empty() {
            compounds.push(parse_compound(trimmed)?);
            current.clear();
            if let Some(cb) = pending.take() {
                combinators.push(cb);
            }
        }

        // skip whitespace
        let mut ws = false;
        while matches!(chars.peek(), Some(c) if c.is_whitespace()) {
            ws = true;
            chars.next();
        }

        // explicit combinator
        if let Some(&c) = chars.peek() {
            if c == '>' || c == '+' || c == '~' {
                let cb = match c {
                    '>' => Combinator::Child,
                    '+' => Combinator::AdjacentSibling,
                    '~' => Combinator::GeneralSibling,
                    _ => Combinator::Descendant,
                };
                chars.next();
                // skip whitespace after combinator
                while matches!(chars.peek(), Some(c) if c.is_whitespace()) {
                    chars.next();
                }
                pending = Some(cb);
                continue;
            }
        }

        // implicit descendant combinator if whitespace separated compounds
        if ws && chars.peek().is_some() && pending.is_none() && !compounds.is_empty() {
            pending = Some(Combinator::Descendant);
        }

        if chars.peek().is_none() {
            break;
        }
    }

    if compounds.is_empty() {
        None
    } else {
        // ensure combinators length
        while combinators.len() + 1 < compounds.len() {
            combinators.push(Combinator::Descendant);
        }
        Some(Selector {
            compounds,
            combinators,
        })
    }
}

/// Read a CSS name, honoring `\x` escapes (e.g. `md\:block` -> `md:block`).
/// Stops at an unescaped `.`, `#`, `:` or `[`.
fn read_css_name(chars: &[char], i: &mut usize) -> String {
    let mut out = String::new();
    while *i < chars.len() {
        let c = chars[*i];
        if c == '\\' {
            *i += 1;
            if *i < chars.len() {
                out.push(chars[*i]);
                *i += 1;
            }
            continue;
        }
        if matches!(c, '.' | '#' | ':' | '[') {
            break;
        }
        out.push(c);
        *i += 1;
    }
    out
}
fn parse_compound(part: &str) -> Option<Compound> {
    let mut comp = Compound::default();
    let chars: Vec<char> = part.chars().collect();
    let is_sep = |c: char| c == '.' || c == '#' || c == ':' || c == '[';
    let mut i = 0;
    // Optional leading type / universal.
    if i < chars.len() && !is_sep(chars[i]) {
        let tag = read_css_name(&chars, &mut i);
        if tag != "*" && !tag.is_empty() {
            // A type selector is a CSS identifier; anything else is not a
            // selector at all (so `selector(!!!)` answers no).
            if !tag
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii())
            {
                return None;
            }
            comp.tag = Some(tag.to_ascii_lowercase());
        }
    }
    while i < chars.len() {
        match chars[i] {
            '.' => {
                i += 1;
                let cls = read_css_name(&chars, &mut i);
                if !cls.is_empty() {
                    comp.classes.push(cls);
                }
            }
            '#' => {
                i += 1;
                let id = read_css_name(&chars, &mut i);
                if !id.is_empty() {
                    comp.id = Some(id);
                }
            }
            ':' => {
                if let Some(pseudo) = read_pseudo(&chars, &mut i) {
                    comp.pseudos.push(pseudo);
                }
            }
            '[' => {
                if let Some(attr) = read_attr(&chars, &mut i) {
                    comp.attrs.push(attr);
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    Some(comp)
}

/// Read one pseudo-class or pseudo-element, with `i` on its `:`, and advance
/// past it.
///
/// `read_css_name` stops at `.`, `#`, `:` and `[`, so a functional
/// pseudo-class with a compound argument (`:not(.active)`) would be cut at
/// `not(` and its argument reparsed as a class of this compound. The balanced
/// argument list is consumed here so `:nth-child(2)` and `:not(...)` arrive
/// whole.
fn read_pseudo(chars: &[char], i: &mut usize) -> Option<String> {
    *i += 1; // the ':'
    let mut pseudo = read_css_name(chars, i);
    if pseudo.ends_with('(') {
        let mut depth = 1usize;
        while *i < chars.len() && depth > 0 {
            let c = chars[*i];
            *i += 1;
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            pseudo.push(c);
        }
    }
    if pseudo.is_empty() {
        return None;
    }
    // Lowercase the pseudo-class name only: a class name inside
    // `:not(.Café)` stays case-sensitive.
    Some(match pseudo.find('(') {
        Some(open) => format!("{}{}", pseudo[..open].to_ascii_lowercase(), &pseudo[open..]),
        None => pseudo.to_ascii_lowercase(),
    })
}

/// Read one attribute selector, with `i` on its `[`, and advance past the `]`.
/// A bracket selector with no name declares nothing, so it answers `None`.
fn read_attr(chars: &[char], i: &mut usize) -> Option<AttrSelector> {
    *i += 1; // the '['
    let start = *i;
    while *i < chars.len()
        && !matches!(chars[*i], ']' | '=' | '~' | '|' | '^' | '$' | '*')
    {
        *i += 1;
    }
    let name: String = chars[start..*i].iter().collect::<String>().trim().to_string();
    // The operator: `=` alone, or one of `~= |= ^= $= *=`.
    let mut op = AttrOp::Present;
    if *i < chars.len() && chars[*i] != ']' {
        if chars[*i] == '=' {
            op = AttrOp::Equals;
            *i += 1;
        } else if *i + 1 < chars.len() && chars[*i + 1] == '=' {
            op = match chars[*i] {
                '~' => AttrOp::Includes,
                '|' => AttrOp::DashMatch,
                '^' => AttrOp::Prefix,
                '$' => AttrOp::Suffix,
                '*' => AttrOp::Substring,
                _ => AttrOp::Present,
            };
            *i += 2;
        } else {
            *i += 1;
        }
    }
    // `None` = no operator, i.e. a presence selector. `Some("")` is a real empty
    // value (`[attr=""]`), which must stay distinct.
    let mut value: Option<String> = None;
    if op != AttrOp::Present {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
        let quote = if *i < chars.len() && (chars[*i] == '"' || chars[*i] == '\'') {
            let q = chars[*i];
            *i += 1;
            Some(q)
        } else {
            None
        };
        let vstart = *i;
        while *i < chars.len() && chars[*i] != ']' && Some(chars[*i]) != quote {
            *i += 1;
        }
        let v: String = chars[vstart..*i].iter().collect();
        if quote.is_some() && *i < chars.len() {
            *i += 1;
        }
        value = Some(v);
    }
    // A trailing `i` (or `s`) flag, as in `[data-x="a" i]`.
    let mut case_insensitive = false;
    while *i < chars.len() && chars[*i] != ']' {
        match chars[*i] {
            'i' | 'I' => case_insensitive = true,
            's' | 'S' => case_insensitive = false,
            _ => {}
        }
        *i += 1;
    }
    if *i < chars.len() && chars[*i] == ']' {
        *i += 1;
    }
    if name.is_empty() {
        return None;
    }
    Some(AttrSelector {
        name,
        op,
        value,
        case_insensitive,
    })
}
