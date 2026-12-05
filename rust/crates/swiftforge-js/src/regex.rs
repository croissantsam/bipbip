//! A tiny backtracking regular-expression matcher for the subset used by
//! real-world JS libraries (character classes, ranges, escapes, anchors,
//! `.`, `*`, `+`, `?`, `{n,m}`, alternation, capturing/named groups and
//! lookaround). No external regex dependency.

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
    /// A parenthesised subpattern. `idx` is `Some(group index)` for a capturing
    /// group (index 0 is capture 1) and `None` for `(?:…)`.
    Group { idx: Option<usize>, alts: Vec<Vec<Piece>> },
    /// A zero-width lookahead/lookbehind assertion: it never consumes text and
    /// never records captures.
    Look { ahead: bool, positive: bool, alts: Vec<Vec<Piece>> },
}

#[derive(Clone, Debug)]
struct Piece {
    atom: Atom,
    min: usize,
    max: Option<usize>,
}

/// Capture spans, indexed by capture number minus one.
type Caps = Vec<Option<(usize, usize)>>;

/// One match: character spans, plus one span per capturing group.
#[derive(Clone, Debug)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub groups: Vec<Option<(usize, usize)>>,
    /// Names declared with `(?<name>…)`, parallel to `groups`.
    pub names: Vec<Option<String>>,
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

/// Recursive-descent parser for the supported subset. `names` is filled in
/// opening-parenthesis order so capture numbers match JS.
struct Parser {
    chars: Vec<char>,
    pos: usize,
    names: Vec<Option<String>>,
}

impl Parser {
    fn new(pattern: &str) -> Self {
        Self { chars: pattern.chars().collect(), pos: 0, names: Vec::new() }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Parse `alt ('|' alt)*`.
    fn alts(&mut self) -> Vec<Vec<Piece>> {
        let mut out = vec![self.alt()];
        while self.eat('|') {
            out.push(self.alt());
        }
        out
    }

    /// Parse one alternative: a sequence of quantified pieces.
    fn alt(&mut self) -> Vec<Piece> {
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = if c == '(' {
                self.group()
            } else {
                self.pos += 1;
                self.atom(c)
            };
            let (min, max) = self.quantifier();
            out.push(Piece { atom, min, max });
        }
        out
    }

    fn group(&mut self) -> Atom {
        self.pos += 1; // '('
        // 0 = capturing, 1 = non-capturing, 2 = lookahead, 3 = lookbehind.
        let mut kind = 0u8;
        let mut positive = true;
        let mut name = None;
        if self.eat('?') {
            match self.peek() {
                Some(':') => {
                    self.pos += 1;
                    kind = 1;
                }
                Some('=') => {
                    self.pos += 1;
                    kind = 2;
                }
                Some('!') => {
                    self.pos += 1;
                    kind = 2;
                    positive = false;
                }
                Some('<') => {
                    self.pos += 1;
                    match self.peek() {
                        Some('=') => {
                            self.pos += 1;
                            kind = 3;
                        }
                        Some('!') => {
                            self.pos += 1;
                            kind = 3;
                            positive = false;
                        }
                        _ => {
                            let mut nm = String::new();
                            while let Some(c) = self.peek() {
                                self.pos += 1;
                                if c == '>' {
                                    break;
                                }
                                nm.push(c);
                            }
                            name = Some(nm);
                        }
                    }
                }
                // An inline modifier such as `(?i` is not supported: keep the
                // group non-capturing instead of treating `?` as a literal.
                _ => kind = 1,
            }
        }
        // Capture numbers are assigned when the parenthesis opens, so nested
        // groups number in JS order.
        let idx = if kind == 0 {
            let i = self.names.len();
            self.names.push(name);
            Some(i)
        } else {
            None
        };
        let alts = self.alts();
        self.eat(')');
        match kind {
            2 => Atom::Look { ahead: true, positive, alts },
            3 => Atom::Look { ahead: false, positive, alts },
            _ => Atom::Group { idx, alts },
        }
    }

    /// `c` has already been consumed.
    fn atom(&mut self, c: char) -> Atom {
        match c {
            '^' => Atom::Start,
            '$' => Atom::End,
            '.' => Atom::Any,
            '[' => self.class(),
            '\\' => self.escape(),
            _ => Atom::Lit(c),
        }
    }

    fn escape(&mut self) -> Atom {
        let c = if self.pos < self.chars.len() {
            self.pos += 1;
            self.chars[self.pos - 1]
        } else {
            '\\'
        };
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

    fn class(&mut self) -> Atom {
        let neg = self.eat('^');
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == ']' {
                self.pos += 1;
                break;
            }
            let first = if c == '\\' {
                self.pos += 1;
                let e = escaped(self.peek().unwrap_or('\\'));
                if e_is_set(&e) {
                    self.pos += 1;
                    items.push(e);
                    continue;
                }
                self.pos += 1;
                match e {
                    ClassItem::Ch(ch) => ch,
                    _ => unreachable!(),
                }
            } else {
                self.pos += 1;
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).copied() != Some(']') {
                self.pos += 1;
                let last = self.peek().unwrap_or(first);
                self.pos += 1;
                items.push(ClassItem::Range(first, last));
            } else {
                items.push(ClassItem::Ch(first));
            }
        }
        Atom::Class { neg, items }
    }

    fn quantifier(&mut self) -> (usize, Option<usize>) {
        let q = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => {
                self.pos += 1;
                let mut a = String::new();
                while let Some(c) = self.peek() {
                    if !c.is_ascii_digit() {
                        break;
                    }
                    a.push(c);
                    self.pos += 1;
                }
                let min = a.parse::<usize>().unwrap_or(0);
                let max = if self.eat(',') {
                    let mut b = String::new();
                    while let Some(c) = self.peek() {
                        if !c.is_ascii_digit() {
                            break;
                        }
                        b.push(c);
                        self.pos += 1;
                    }
                    if b.is_empty() {
                        None
                    } else {
                        b.parse::<usize>().ok()
                    }
                } else {
                    Some(min)
                };
                self.eat('}');
                (min, max)
            }
            _ => (1, Some(1)),
        };
        // Consume the non-greedy marker so it is not parsed as a quantifier on
        // its own. Matching itself stays greedy.
        if q != (1, Some(1)) {
            self.eat('?');
        }
        q
    }
}

fn e_is_set(e: &ClassItem) -> bool {
    !matches!(e, ClassItem::Ch(_))
}

fn compile(pattern: &str) -> (Vec<Vec<Piece>>, Vec<Option<String>>) {
    let mut p = Parser::new(pattern);
    let alts = p.alts();
    (alts, p.names)
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Match a single atom at `pos`, recording captures for a capturing group.
/// Anchors and lookarounds are handled by `rec` and never reach here.
fn atom_once(atom: &Atom, text: &[char], pos: usize, ic: bool, caps: &mut Caps) -> Option<usize> {
    match atom {
        Atom::Lit(x) => {
            if pos < text.len() && eq_char(text[pos], *x, ic) {
                Some(pos + 1)
            } else {
                None
            }
        }
        Atom::Any => {
            if pos < text.len() && text[pos] != '\n' {
                Some(pos + 1)
            } else {
                None
            }
        }
        Atom::Class { neg, items } => {
            if pos < text.len() && (class_matches(items, text[pos], ic) != *neg) {
                Some(pos + 1)
            } else {
                None
            }
        }
        Atom::Group { idx, alts } => {
            let end = match_alts(alts, text, pos, ic, caps)?;
            if let Some(i) = idx {
                if *i < caps.len() {
                    caps[*i] = Some((pos, end));
                }
            }
            Some(end)
        }
        Atom::Start | Atom::End | Atom::WordBoundary(_) | Atom::Look { .. } => None,
    }
}

fn match_alts(
    alts: &[Vec<Piece>],
    text: &[char],
    pos: usize,
    ic: bool,
    caps: &mut Caps,
) -> Option<usize> {
    for alt in alts {
        let saved = caps.clone();
        if let Some(end) = match_pieces(alt, text, pos, ic, caps) {
            return Some(end);
        }
        *caps = saved;
    }
    None
}

/// Try to match `pieces` starting at character index `pos`. Returns the end
/// index on success and leaves the captures of that path in `caps`.
fn match_pieces(pieces: &[Piece], text: &[char], pos: usize, ic: bool, caps: &mut Caps) -> Option<usize> {
    if pieces.is_empty() {
        return Some(pos);
    }
    let piece = &pieces[0];
    match &piece.atom {
        Atom::Look { ahead, positive, alts } => {
            let hit = look_ok(*ahead, alts, text, pos, ic, caps.len());
            return if hit == *positive {
                match_pieces(&pieces[1..], text, pos, ic, caps)
            } else {
                None
            };
        }
        Atom::Start => {
            if pos != 0 {
                return None;
            }
            return match_pieces(&pieces[1..], text, pos, ic, caps);
        }
        Atom::End => {
            if pos != text.len() {
                return None;
            }
            return match_pieces(&pieces[1..], text, pos, ic, caps);
        }
        Atom::WordBoundary(want) => {
            let left = pos > 0 && is_word_char(text[pos - 1]);
            let right = pos < text.len() && is_word_char(text[pos]);
            if (left != right) != *want {
                return None;
            }
            return match_pieces(&pieces[1..], text, pos, ic, caps);
        }
        _ => {}
    }
    let limit = piece.max.unwrap_or(text.len().saturating_sub(pos)).max(piece.min);
    let mut count = limit;
    loop {
        let saved = caps.clone();
        let mut p = pos;
        let mut ok = true;
        for _ in 0..count {
            match atom_once(&piece.atom, text, p, ic, caps) {
                Some(e) => p = e,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            if let Some(end) = match_pieces(&pieces[1..], text, p, ic, caps) {
                return Some(end);
            }
        }
        *caps = saved;
        if count == piece.min {
            return None;
        }
        count -= 1;
    }
}

/// Whether a lookaround assertion holds at `pos`. Captures made inside a
/// lookaround are discarded: the assertion is zero-width.
fn look_ok(ahead: bool, alts: &[Vec<Piece>], text: &[char], pos: usize, ic: bool, ncaps: usize) -> bool {
    if ahead {
        let mut scratch = vec![None; ncaps];
        match_alts(alts, text, pos, ic, &mut scratch).is_some()
    } else {
        let mut hit = false;
        for start in 0..=pos {
            let mut scratch = vec![None; ncaps];
            if match_alts(alts, text, start, ic, &mut scratch) == Some(pos) {
                hit = true;
                break;
            }
        }
        hit
    }
}

/// All (leftmost, non-overlapping) matches with their capture spans, honoring
/// the `i` flag; all matches when `all`, otherwise just the first.
pub fn find(pattern: &str, flags: &str, text: &str, all: bool) -> Vec<Match> {
    let (alts, names) = compile(pattern);
    let chars: Vec<char> = text.chars().collect();
    let ic = flags.contains('i');
    let ncaps = names.len();
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= chars.len() {
        let mut caps: Caps = vec![None; ncaps];
        match match_alts(&alts, &chars, pos, ic, &mut caps) {
            Some(end) => {
                out.push(Match { start: pos, end, groups: caps, names: names.clone() });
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

/// Character-index spans of matches honoring flags (`i`, `g`).
/// Always finds all non-overlapping matches when `all` is true, or just the first when false.
pub fn find_matches_with_flags(pattern: &str, flags: &str, text: &str, all: bool) -> Vec<(usize, usize)> {
    find(pattern, flags, text, all).into_iter().map(|m| (m.start, m.end)).collect()
}

pub fn test(pattern: &str, text: &str) -> bool {
    !find_matches_with_flags(pattern, "", text, false).is_empty()
}

/// Replace matches (all if `g` flag is set, otherwise first); `replacer`
/// receives the match with its capture spans.
pub fn replace_with_flags(
    pattern: &str,
    flags: &str,
    text: &str,
    mut replacer: impl FnMut(&Match) -> String,
) -> String {
    let matches = find(pattern, flags, text, flags.contains('g'));
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut last = 0;
    for m in matches {
        if m.start < last {
            continue;
        }
        out.extend(chars[last..m.start].iter());
        out.push_str(&replacer(&m));
        last = m.end;
    }
    out.extend(chars[last..].iter());
    out
}
