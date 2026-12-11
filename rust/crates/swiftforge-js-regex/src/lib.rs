//! A tiny backtracking regular-expression matcher for the subset used by
//! real-world JS libraries (character classes, ranges, escapes, anchors,
//! `.`, `*`, `+`, `?`, `{n,m}`, alternation, capturing/named groups and
//! lookaround). No external regex dependency.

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

struct Piece {
    atom: Atom,
    min: usize,
    max: Option<usize>,
    /// A trailing `?` (`*?`, `+?`, `??`, `{n,m}?`): the repetition tries its
    /// fewest occurrences first and gives the rest of the pattern the longest
    /// chance. Lexers are built on this (`/[^]*?(?=\{\{)/` stops at the next
    /// `{{` only when the quantifier is lazy), so it has to backtrack in the
    /// other order from a greedy piece.
    lazy: bool,
}

/// Capture spans, indexed by capture number minus one.
type Caps = Vec<Option<(usize, usize)>>;

/// One match: character spans, plus one span per capturing group.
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
            let (min, max, lazy) = self.quantifier();
            out.push(Piece { atom, min, max, lazy });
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

    /// A `\xHH`, `\uHHHH`, `\u{H…}` or `\0` escape: the character it names.
    /// `kind` is the letter just consumed; the position is left after the
    /// digits. A missing digit answers `None`, and the caller keeps the letter
    /// as a literal, which is what JS does for an incomplete escape.
    fn code_escape(&mut self, kind: char) -> Option<char> {
        let mut digits = String::new();
        if kind == 'u' && self.peek() == Some('{') {
            self.pos += 1;
            while let Some(c) = self.peek() {
                self.pos += 1;
                if c == '}' {
                    break;
                }
                digits.push(c);
            }
        } else {
            let want = if kind == 'x' { 2 } else { 4 };
            for _ in 0..want {
                match self.peek() {
                    Some(c) if c.is_ascii_hexdigit() => {
                        digits.push(c);
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            if digits.len() != want {
                return None;
            }
        }
        u32::from_str_radix(&digits, 16)
            .ok()
            .and_then(char::from_u32)
    }

    /// One escape inside `[…]`. A single character stays a possible range
    /// endpoint (`[\x00-\x1f]`); a set (`\d`, `\W`, …) is kept whole.
    fn class_escape(&mut self) -> ClassItem {
        let c = self.peek().unwrap_or('\\');
        self.pos += 1;
        match c {
            'x' | 'u' => match self.code_escape(c) {
                Some(ch) => ClassItem::Ch(ch),
                None => ClassItem::Ch(c),
            },
            '0' => ClassItem::Ch('\u{0}'),
            // Inside a class `\b` is a backspace, not a word boundary.
            'b' => ClassItem::Ch('\u{8}'),
            'n' => ClassItem::Ch('\n'),
            't' => ClassItem::Ch('\t'),
            'r' => ClassItem::Ch('\r'),
            'f' => ClassItem::Ch('\u{c}'),
            'v' => ClassItem::Ch('\u{b}'),
            other => escaped(other),
        }
    }

    fn escape(&mut self) -> Atom {
        let c = self.peek().unwrap_or('\\');
        self.pos += 1;
        match c {
            'x' | 'u' => match self.code_escape(c) {
                Some(ch) => Atom::Lit(ch),
                None => Atom::Lit(c),
            },
            '0' => Atom::Lit('\u{0}'),
            'f' => Atom::Lit('\u{c}'),
            'v' => Atom::Lit('\u{b}'),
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
                // `\d`/`\w`/… is a set, not a range endpoint: keep it whole.
                match self.class_escape() {
                    ClassItem::Ch(ch) => ch,
                    set => {
                        items.push(set);
                        continue;
                    }
                }
            } else {
                self.pos += 1;
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).copied() != Some(']') {
                self.pos += 1;
                // The endpoint may be an escape too (`[\x00-\x1f]`).
                let last = if self.peek() == Some('\\') {
                    self.pos += 1;
                    match self.class_escape() {
                        ClassItem::Ch(ch) => ch,
                        _ => first,
                    }
                } else {
                    let c = self.peek().unwrap_or(first);
                    self.pos += 1;
                    c
                };
                items.push(ClassItem::Range(first, last));
            } else {
                items.push(ClassItem::Ch(first));
            }
        }
        Atom::Class { neg, items }
    }

    fn quantifier(&mut self) -> (usize, Option<usize>, bool) {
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
        // A trailing `?` after a quantifier is the non-greedy marker; on its
        // own (`a?`) it is the quantifier itself and is greedy.
        let lazy = q != (1, Some(1)) && self.eat('?');
        (q.0, q.1, lazy)
    }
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
fn atom_once(atom: &Atom, text: &[char], pos: usize, ctx: Flags, caps: &mut Caps) -> Option<usize> {
    match atom {
        Atom::Lit(x) => {
            if pos < text.len() && eq_char(text[pos], *x, ctx.ic) {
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
            if pos < text.len() && (class_matches(items, text[pos], ctx.ic) != *neg) {
                Some(pos + 1)
            } else {
                None
            }
        }
        Atom::Group { idx, alts } => {
            let end = match_alts(alts, text, pos, ctx, caps)?;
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
    ctx: Flags,
    caps: &mut Caps,
) -> Option<usize> {
    for alt in alts {
        let saved = caps.clone();
        if let Some(end) = match_pieces(alt, text, pos, ctx, caps) {
            return Some(end);
        }
        *caps = saved;
    }
    None
}

/// The flags the matcher itself reads; the rest (how the scan starts, whether
/// it is stateful) are decided where the scan begins.
#[derive(Clone, Copy)]
pub(crate) struct Flags {
    pub(crate) ic: bool,
    /// `m`: `^`/`$` assert at line ends as well as at the string ends.
    pub(crate) multiline: bool,
}

/// Try to match `pieces` starting at character index `pos`. Returns the end
/// index on success and leaves the captures of that path in `caps`.
fn match_pieces(pieces: &[Piece], text: &[char], pos: usize, ctx: Flags, caps: &mut Caps) -> Option<usize> {
    if pieces.is_empty() {
        return Some(pos);
    }
    let piece = &pieces[0];
    match &piece.atom {
        Atom::Look { ahead, positive, alts } => {
            let hit = look_ok(*ahead, alts, text, pos, ctx);
            return if hit == *positive {
                match_pieces(&pieces[1..], text, pos, ctx, caps)
            } else {
                None
            };
        }
        Atom::Start => {
            // `m` makes `^` a line start: the string start, or just after `\n`.
            let at_start = pos == 0 || (ctx.multiline && pos > 0 && text[pos - 1] == '\n');
            if !at_start {
                return None;
            }
            return match_pieces(&pieces[1..], text, pos, ctx, caps);
        }
        Atom::End => {
            // `m` makes `$` a line end: the string end, or just before `\n`.
            let at_end = pos == text.len() || (ctx.multiline && pos < text.len() && text[pos] == '\n');
            if !at_end {
                return None;
            }
            return match_pieces(&pieces[1..], text, pos, ctx, caps);
        }
        Atom::WordBoundary(want) => {
            let left = pos > 0 && is_word_char(text[pos - 1]);
            let right = pos < text.len() && is_word_char(text[pos]);
            if (left != right) != *want {
                return None;
            }
            return match_pieces(&pieces[1..], text, pos, ctx, caps);
        }
        _ => {}
    }
    // A quantifier can consume at most every remaining character, so that is
    // the bound of an unbounded one. A lazy piece walks the same counts in the
    // opposite order: fewest first, then one more while the rest fails.
    let limit = piece.max.unwrap_or(text.len().saturating_sub(pos)).max(piece.min);
    let mut count = if piece.lazy { piece.min } else { limit };
    loop {
        let saved = caps.clone();
        let mut p = pos;
        let mut ok = true;
        for _ in 0..count {
            match atom_once(&piece.atom, text, p, ctx, caps) {
                Some(e) => p = e,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            if let Some(end) = match_pieces(&pieces[1..], text, p, ctx, caps) {
                return Some(end);
            }
        }
        *caps = saved;
        if piece.lazy {
            if count == limit {
                return None;
            }
            count += 1;
        } else {
            if count == piece.min {
                return None;
            }
            count -= 1;
        }
    }
}

/// Whether a lookaround assertion holds at `pos`. Captures made inside an
/// assertion are discarded (a documented limit), so the scratch capture list
/// stays empty and `atom_once` drops them through its bounds check.
fn look_ok(ahead: bool, alts: &[Vec<Piece>], text: &[char], pos: usize, ctx: Flags) -> bool {
    if ahead {
        return match_alts(alts, text, pos, ctx, &mut Caps::new()).is_some();
    }
    (0..=pos).any(|start| match_alts(alts, text, start, ctx, &mut Caps::new()) == Some(pos))
}

/// All (leftmost, non-overlapping) matches with their capture spans, honoring
/// the `i` flag; all matches when `all`, otherwise just the first.
pub fn find(pattern: &str, flags: &str, text: &str, all: bool) -> Vec<Match> {
    find_from(pattern, flags, text, 0, all)
}

/// `find`, scanning from a character offset: how a `g` regex honors
/// `lastIndex`. `^` still means the start of `text`, not of the scan (JS
/// without the `m` flag).
pub fn find_from(
    pattern: &str,
    flags: &str,
    text: &str,
    from: usize,
    all: bool,
) -> Vec<Match> {
    let (alts, names) = compile(pattern);
    let chars: Vec<char> = text.chars().collect();
    let ctx = Flags {
        ic: flags.contains('i'),
        multiline: flags.contains('m'),
    };
    // `y`: every attempt starts exactly at `from` and never scans forward.
    let sticky = flags.contains('y');
    let ncaps = names.len();
    let mut out = Vec::new();
    let mut pos = from.min(chars.len());
    while pos <= chars.len() {
        let mut caps: Caps = vec![None; ncaps];
        match match_alts(&alts, &chars, pos, ctx, &mut caps) {
            Some(end) => {
                out.push(Match { start: pos, end, groups: caps, names: names.clone() });
                if !all {
                    break;
                }
                pos = if end > pos { end } else { pos + 1 };
            }
            None => {
                if sticky {
                    break;
                }
                pos += 1;
            }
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
    from: usize,
    mut replacer: impl FnMut(&Match) -> String,
) -> (String, Option<usize>) {
    let matches = find_from(pattern, flags, text, from, flags.contains('g'));
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut last = 0;
    let mut last_end = None;
    // `find` yields non-overlapping matches in order, so they never go back.
    for m in matches {
        out.extend(chars[last..m.start].iter());
        out.push_str(&replacer(&m));
        last = m.end;
        last_end = Some(m.end);
    }
    out.extend(chars[last..].iter());
    (out, last_end)
}
