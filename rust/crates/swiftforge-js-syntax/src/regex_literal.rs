//! Early errors of a RegExp literal.
//!
//! A literal is checked when the lexer reads it: its flags, and the group
//! structure the grammar rejects. The matcher lives in `swiftforge-js-regex`;
//! this module only decides whether the literal is a SyntaxError before the
//! program runs, which is what a `negative: parse` test asserts.

use crate::error::{syntax, Result};

/// Reject a RegExp literal the grammar does not allow. `flags` are the letters
/// after the closing `/`, `pattern` the text between the slashes.
pub(crate) fn check_regex(pattern: &str, flags: &str) -> Result<()> {
    check_flags(flags)?;
    let unicode = flags.contains('u') || flags.contains('v');
    check_structure(pattern, unicode)
}

/// Each flag letter is known, appears once, and `u` and `v` never meet.
fn check_flags(flags: &str) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for c in flags.chars() {
        if !"dgimsuvy".contains(c) {
            return Err(syntax(format!("invalid regular expression flag '{c}'")));
        }
        if !seen.insert(c) {
            return Err(syntax(format!("duplicate regular expression flag '{c}'")));
        }
    }
    if seen.contains(&'u') && seen.contains(&'v') {
        return Err(syntax("the 'u' and 'v' flags cannot be used together"));
    }
    Ok(())
}

/// One pass over the pattern: balanced groups and classes, a named group with a
/// valid name, and a quantifier with something to repeat. Escape sequences and
/// class contents are left to the matcher, so a valid pattern is never refused
/// here.
fn check_structure(pattern: &str, unicode: bool) -> Result<()> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let mut depth = 0usize;
    // Each named group and the alternatives that enclose it. Two groups may
    // share a name only when they sit in different alternatives.
    let mut names: Vec<(String, Vec<u32>)> = Vec::new();
    // One counter per open group, plus the top level at index 0.
    let mut alternatives: Vec<u32> = vec![0];
    // True when the last item is something a quantifier may repeat.
    let mut atom = false;
    let mut in_class = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            if i + 1 >= chars.len() {
                return Err(syntax("a regular expression cannot end with '\\'"));
            }
            i += 2;
            atom = true;
            continue;
        }
        if in_class {
            if c == ']' {
                in_class = false;
                atom = true;
            }
            i += 1;
            continue;
        }
        match c {
            '[' => {
                in_class = true;
                atom = false;
                i += 1;
            }
            '(' => {
                depth += 1;
                atom = false;
                i += 1;
                alternatives.push(0);
                if i < chars.len() && chars[i] == '?' {
                    i = skip_group_prefix(&chars, i + 1, &alternatives, &mut names)?;
                }
            }
            ')' => {
                if depth == 0 {
                    return Err(syntax("unmatched ')' in a regular expression"));
                }
                depth -= 1;
                // The top-level counter stays: `a|b` at depth 0 is two
                // alternatives too.
                if alternatives.len() > 1 {
                    alternatives.pop();
                }
                atom = true;
                i += 1;
            }
            '*' | '+' | '?' => {
                if !atom {
                    return Err(syntax("nothing to repeat in a regular expression"));
                }
                i += 1;
                // A lazy `?` after `*` or `+`.
                if c != '?' && i < chars.len() && chars[i] == '?' {
                    i += 1;
                }
            }
            '{' => match quantifier(&chars, i) {
                Some((min, max, end)) => {
                    if unicode && max < min {
                        return Err(syntax("a quantifier range is out of order"));
                    }
                    i = end;
                    if i < chars.len() && chars[i] == '?' {
                        i += 1;
                    }
                }
                // Without `u`, Annex B reads a lone `{` as a literal.
                None => {
                    atom = true;
                    i += 1;
                }
            },
            '|' => {
                *alternatives.last_mut().unwrap() += 1;
                atom = false;
                i += 1;
            }
            _ => {
                atom = true;
                i += 1;
            }
        }
    }
    if in_class {
        return Err(syntax("unterminated character class in a regular expression"));
    }
    if depth > 0 {
        return Err(syntax("unterminated group in a regular expression"));
    }
    Ok(())
}

/// The text after `(?`: a plain group prefix (`:`, `=`, `!`), a lookbehind
/// (`<=`, `<!`), a named group (`<name>`), or the flag letters of a modifier
/// group (`im:`). Answers the index after it, and records a group name.
fn skip_group_prefix(
    chars: &[char],
    i: usize,
    alternatives: &[u32],
    names: &mut Vec<(String, Vec<u32>)>,
) -> Result<usize> {
    if i < chars.len() && chars[i] == '<' {
        let start = i + 1;
        if matches!(chars.get(start), Some('=') | Some('!')) {
            return Ok(start + 1);
        }
        let (name, next) = group_name(chars, start)?;
        // The duplicate-named-groups proposal allows one name per alternative.
        if names.iter().any(|(n, path)| *n == name && *path == alternatives) {
            return Err(syntax(format!(
                "duplicate regular expression group name '{name}'"
            )));
        }
        names.push((name, alternatives.to_vec()));
        return Ok(next);
    }
    // `(?im:` and `(?im-s:`, the modifier groups: the letters run to `:`.
    let mut j = i;
    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '-') {
        j += 1;
    }
    if j > i && chars.get(j) == Some(&':') {
        return Ok(j + 1);
    }
    Ok(i + 1)
}

/// `<name>` of a named group: IdentifierStart then IdentifierContinue, with a
/// `\` escape allowed anywhere.
fn group_name(chars: &[char], start: usize) -> Result<(String, usize)> {
    let mut name = String::new();
    let mut j = start;
    while j < chars.len() && chars[j] != '>' {
        name.push(chars[j]);
        j += 1;
    }
    if j >= chars.len() {
        return Err(syntax("unterminated regular expression group name"));
    }
    let mut chars_seen = 0;
    for (k, c) in name.chars().enumerate() {
        let ok = if c == '\\' {
            true
        } else if k == 0 {
            c == '_' || c == '$' || c.is_alphabetic()
        } else {
            c == '_' || c == '$' || c.is_alphanumeric()
        };
        if !ok {
            return Err(syntax(format!("invalid regular expression group name '{name}'")));
        }
        chars_seen += 1;
    }
    if chars_seen == 0 {
        return Err(syntax("an empty regular expression group name"));
    }
    Ok((name, j + 1))
}

/// `{n}`, `{n,}` or `{n,m}` starting at `i`. Answers the bounds and the index
/// after `}`.
fn quantifier(chars: &[char], i: usize) -> Option<(u32, u32, usize)> {
    let mut j = i + 1;
    let mut min = String::new();
    while j < chars.len() && chars[j].is_ascii_digit() {
        min.push(chars[j]);
        j += 1;
    }
    if min.is_empty() {
        return None;
    }
    let min: u32 = min.parse().ok()?;
    if chars.get(j) == Some(&'}') {
        return Some((min, min, j + 1));
    }
    if chars.get(j) != Some(&',') {
        return None;
    }
    j += 1;
    let mut max = String::new();
    while j < chars.len() && chars[j].is_ascii_digit() {
        max.push(chars[j]);
        j += 1;
    }
    if chars.get(j) != Some(&'}') {
        return None;
    }
    let max = if max.is_empty() { u32::MAX } else { max.parse().ok()? };
    Some((min, max, j + 1))
}
