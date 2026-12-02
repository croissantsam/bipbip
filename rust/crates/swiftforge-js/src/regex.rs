//! A tiny backtracking regular-expression matcher for the subset used by
//! real-world JS libraries (character classes, ranges, escapes, anchors,
//! `.`, `*`, `+`, `?`, `{n,m}`, alternation). No external regex dependency.

#[derive(Clone, Debug)]
enum ClassItem {
    Ch(char),
    Range(char, char),
    Digit,
    Word,
    Space,
    NotDigit,
    NotWord,
    NotSpace,
}

#[derive(Clone, Debug)]
enum Atom {
    Lit(char),
    Any,
    Class { neg: bool, items: Vec<ClassItem> },
    Start,
    End,
    WordBoundary(bool),
}

#[derive(Clone, Debug)]
struct Piece {
    atom: Atom,
    min: usize,
    max: Option<usize>,
}

fn eq_char(a: char, b: char, ignore_case: bool) -> bool {
    if a == b {
        return true;
    }
    if ignore_case {
        a.to_ascii_lowercase() == b.to_ascii_lowercase()
    } else {
        false
    }
}

fn class_matches(items: &[ClassItem], c: char, ignore_case: bool) -> bool {
    items.iter().any(|it| match it {
        ClassItem::Ch(x) => eq_char(*x, c, ignore_case),
        ClassItem::Range(a, b) => {
            if !ignore_case {
                *a <= c && c <= *b
            } else {
                let cl = c.to_ascii_lowercase();
                let cu = c.to_ascii_uppercase();
                (*a <= cl && cl <= *b) || (*a <= cu && cu <= *b)
            }
        }
        ClassItem::Digit => c.is_ascii_digit(),
        ClassItem::Word => c.is_ascii_alphanumeric() || c == '_',
        ClassItem::Space => c.is_whitespace(),
        ClassItem::NotDigit => !c.is_ascii_digit(),
        ClassItem::NotWord => !(c.is_ascii_alphanumeric() || c == '_'),
        ClassItem::NotSpace => !c.is_whitespace(),
    })
}

fn escaped(c: char) -> ClassItem {
    match c {
        'd' => ClassItem::Digit,
        'w' => ClassItem::Word,
        's' => ClassItem::Space,
        'D' => ClassItem::NotDigit,
        'W' => ClassItem::NotWord,
        'S' => ClassItem::NotSpace,
        other => ClassItem::Ch(other),
    }
}

/// Parse one alternative into pieces.
fn parse_alt(chars: &[char], i: &mut usize) -> Vec<Piece> {
    let mut out = Vec::new();
    while *i < chars.len() && chars[*i] != '|' && chars[*i] != ')' {
        // Group: `( ... )`, `(?: ... )`, `(?= ... )`, `(?! ... )`, lookbehind.
        // Captures are not modelled; the group is transparent for matching,
        // so its inner pieces are inlined.
        if chars[*i] == '(' {
            *i += 1;
            if *i < chars.len() && chars[*i] == '?' {
                *i += 1;
                if *i < chars.len() && chars[*i] == ':' {
                    *i += 1;
                } else if *i < chars.len() && (chars[*i] == '=' || chars[*i] == '!') {
                    *i += 1;
                } else if *i < chars.len() && chars[*i] == '<' {
                    *i += 1;
                    if *i < chars.len() && (chars[*i] == '=' || chars[*i] == '!') { *i += 1; }
                }
            }
            let mut inner = Vec::new();
            loop {
                inner.extend(parse_alt(chars, i));
                if *i < chars.len() && chars[*i] == '|' { *i += 1; } else { break; }
            }
            if *i < chars.len() && chars[*i] == ')' { *i += 1; }
            out.extend(inner);
            continue;
        }
        let atom = match chars[*i] {
            '^' => { *i += 1; Atom::Start }
            '$' => { *i += 1; Atom::End }
            '.' => { *i += 1; Atom::Any }
            '[' => {
                *i += 1;
                let neg = *i < chars.len() && chars[*i] == '^';
                if neg { *i += 1; }
                let mut items = Vec::new();
                while *i < chars.len() && chars[*i] != ']' {
                    let first = if chars[*i] == '\\' && *i + 1 < chars.len() {
                        *i += 1;
                        let e = escaped(chars[*i]);
                        *i += 1;
                        if !matches!(e, ClassItem::Ch(_)) { items.push(e); continue; }
                        match e { ClassItem::Ch(c) => c, _ => unreachable!() }
                    } else {
                        let c = chars[*i];
                        *i += 1;
                        c
                    };
                    if *i + 1 < chars.len() && chars[*i] == '-' && chars[*i + 1] != ']' {
                        *i += 1;
                        let last = chars[*i];
                        *i += 1;
                        items.push(ClassItem::Range(first, last));
                    } else {
                        items.push(ClassItem::Ch(first));
                    }
                }
                if *i < chars.len() && chars[*i] == ']' { *i += 1; }
                Atom::Class { neg, items }
            }
            '\\' => {
                *i += 1;
                let c = if *i < chars.len() { chars[*i] } else { '\\' };
                *i += 1;
                match c {
                    'd' | 'w' | 's' | 'D' | 'W' | 'S' => {
                        Atom::Class { neg: false, items: vec![escaped(c)] }
                    }
                    'b' => Atom::WordBoundary(true),
                    'B' => Atom::WordBoundary(false),
                    'n' => Atom::Lit('\n'),
                    't' => Atom::Lit('\t'),
                    'r' => Atom::Lit('\r'),
                    other => Atom::Lit(other),
                }
            }
            c => { *i += 1; Atom::Lit(c) }
        };
        let (min, max) = if *i >= chars.len() {
            (1, Some(1))
        } else {
            let q = match chars[*i] {
                '*' => { *i += 1; (0, None) }
                '+' => { *i += 1; (1, None) }
                '?' => { *i += 1; (0, Some(1)) }
                '{' => {
                    *i += 1;
                    let mut a = String::new();
                    while *i < chars.len() && chars[*i].is_ascii_digit() { a.push(chars[*i]); *i += 1; }
                    let min = a.parse::<usize>().unwrap_or(0);
                    let max = if *i < chars.len() && chars[*i] == ',' {
                        *i += 1;
                        let mut b = String::new();
                        while *i < chars.len() && chars[*i].is_ascii_digit() { b.push(chars[*i]); *i += 1; }
                        if b.is_empty() { None } else { b.parse::<usize>().ok() }
                    } else { Some(min) };
                    if *i < chars.len() && chars[*i] == '}' { *i += 1; }
                    (min, max)
                }
                _ => (1, Some(1)),
            };
            // Consume optional non-greedy '?' modifier so it isn't parsed as a separate atom.
            if (q != (1, Some(1))) && *i < chars.len() && chars[*i] == '?' {
                *i += 1;
            }
            q
        };
        out.push(Piece { atom, min, max });
    }
    out
}

fn parse(pattern: &str) -> Vec<Vec<Piece>> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let mut alts = Vec::new();
    loop {
        alts.push(parse_alt(&chars, &mut i));
        if i < chars.len() && chars[i] == '|' { i += 1; } else { break; }
    }
    alts
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn atom_consumes(atom: &Atom, c: char, pos: usize, len: usize, ignore_case: bool) -> bool {
    match atom {
        Atom::Lit(x) => pos < len && eq_char(c, *x, ignore_case),
        Atom::Any => pos < len && c != '\n',
        Atom::Class { neg, items } => pos < len && (class_matches(items, c, ignore_case) != *neg),
        Atom::Start | Atom::End | Atom::WordBoundary(_) => false,
    }
}

/// Try to match `pieces` starting at character index `pos`. Returns the end
/// index on success.
fn match_pieces(pieces: &[Piece], text: &[char], pos: usize, ignore_case: bool) -> Option<usize> {
    fn rec(pieces: &[Piece], text: &[char], pos: usize, k: usize, ignore_case: bool) -> Option<usize> {
        if k == pieces.len() { return Some(pos); }
        let piece = &pieces[k];
        match piece.atom {
            Atom::Start => {
                if pos == 0 { rec(pieces, text, pos, k + 1, ignore_case) } else { None }
            }
            Atom::End => {
                if pos == text.len() { rec(pieces, text, pos, k + 1, ignore_case) } else { None }
            }
            Atom::WordBoundary(want_boundary) => {
                let left = pos > 0 && is_word_char(text[pos - 1]);
                let right = pos < text.len() && is_word_char(text[pos]);
                if (left != right) == want_boundary {
                    rec(pieces, text, pos, k + 1, ignore_case)
                } else {
                    None
                }
            }
            _ => {
                let limit = piece.max.unwrap_or(text.len() - pos).min(text.len() - pos);
                let mut count = limit;
                loop {
                    if count < piece.min { return None; }
                    let mut p = pos;
                    let mut ok = true;
                    for _ in 0..count {
                        if p >= text.len() || !atom_consumes(&piece.atom, text[p], p, text.len(), ignore_case) {
                            ok = false;
                            break;
                        }
                        p += 1;
                    }
                    if ok {
                        if let Some(end) = rec(pieces, text, p, k + 1, ignore_case) { return Some(end); }
                    }
                    if count == piece.min { break; }
                    count -= 1;
                }
                None
            }
        }
    }
    rec(pieces, text, pos, 0, ignore_case)
}

/// Character-index spans of matches honoring flags (`i`, `g`).
/// Always finds all non-overlapping matches when `all` is true, or just the first when false.
pub fn find_matches_with_flags(pattern: &str, flags: &str, text: &str, all: bool) -> Vec<(usize, usize)> {
    let alts = parse(pattern);
    let chars: Vec<char> = text.chars().collect();
    let ignore_case = flags.contains('i');
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= chars.len() {
        let mut found = None;
        for alt in &alts {
            if let Some(end) = match_pieces(alt, &chars, pos, ignore_case) {
                found = Some(end);
                break;
            }
        }
        match found {
            Some(end) => {
                out.push((pos, end));
                if !all {
                    break;
                }
                pos = if end > pos { end } else { pos + 1 };
            }
            None => pos += 1,
        }
    }
    out
}

/// Character-index spans of all (leftmost, non-overlapping) matches.
pub fn find_matches(pattern: &str, text: &str) -> Vec<(usize, usize)> {
    find_matches_with_flags(pattern, "", text, true)
}

pub fn test(pattern: &str, text: &str) -> bool {
    !find_matches_with_flags(pattern, "", text, false).is_empty()
}

pub fn test_with_flags(pattern: &str, flags: &str, text: &str) -> bool {
    !find_matches_with_flags(pattern, flags, text, false).is_empty()
}

/// Replace matches (all if `g` flag is set, otherwise first); `replacer` receives the matched substring.
pub fn replace_with_flags(
    pattern: &str,
    flags: &str,
    text: &str,
    mut replacer: impl FnMut(&str) -> String,
) -> String {
    let global = flags.contains('g');
    let spans = find_matches_with_flags(pattern, flags, text, global);
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut last = 0;
    for (a, b) in spans {
        if a < last { continue; }
        out.extend(chars[last..a].iter());
        let m: String = chars[a..b].iter().collect();
        out.push_str(&replacer(&m));
        last = b;
    }
    out.extend(chars[last..].iter());
    out
}

/// Replace all matches; `replacer` receives the matched substring.
pub fn replace_with(pattern: &str, text: &str, replacer: impl FnMut(&str) -> String) -> String {
    replace_with_flags(pattern, "g", text, replacer)
}
