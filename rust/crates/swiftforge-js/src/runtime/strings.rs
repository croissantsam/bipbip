use super::*;

pub(crate) fn format_radix(n: f64, radix: u32) -> String {
    let mut v = n.trunc() as i64;
    if v == 0 { return "0".to_string(); }
    let neg = v < 0;
    if neg { v = -v; }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while v > 0 {
        out.push(digits[(v % radix as i64) as usize] as char);
        v /= radix as i64;
    }
    if neg { out.push('-'); }
    out.iter().rev().collect()
}

pub(crate) fn fmt_number_pub(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// A string's `length`, in UTF-16 code units as JS counts it: a character
/// outside the BMP (a surrogate pair) is two units.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

thread_local! {
    /// Whether a string is pure ASCII, remembered per allocation.
    ///
    /// This is what keeps UTF-16 indexing and `length` O(1) on the strings that
    /// dominate a real page — bundles, CSV, HTML. Scanning a multi-kilobyte
    /// string per access turns an ordinary `charCodeAt(i++)` parse loop over a
    /// 150 kB file into O(n²): d3-dsv's tokenizer alone took ~48 s that way.
    /// The flag is a function of the content, which is immutable, so an entry
    /// never goes stale; a dead entry is pruned on insertion.
    static ASCII_STRINGS: std::cell::RefCell<
        std::collections::HashMap<usize, (std::rc::Weak<str>, bool)>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Boundary for the ASCII cache: past it, dead entries are pruned.
const ASCII_CACHE_LIMIT: usize = 4096;

pub(crate) fn string_is_ascii(s: &std::rc::Rc<str>) -> bool {
    let key = std::rc::Rc::as_ptr(s) as *const () as usize;
    let cached = ASCII_STRINGS.with(|c| {
        let c = c.borrow();
        match c.get(&key) {
            // The upgraded `Rc` has to be *this* allocation: a freed string's
            // address can be reused by another one.
            Some((w, ascii)) => {
                w.upgrade().filter(|rc| std::rc::Rc::ptr_eq(rc, s)).map(|_| *ascii)
            }
            None => None,
        }
    });
    if let Some(ascii) = cached {
        return ascii;
    }
    let ascii = s.is_ascii();
    ASCII_STRINGS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= ASCII_CACHE_LIMIT {
            c.retain(|_, (w, _)| w.strong_count() > 0);
        }
        c.insert(key, (std::rc::Rc::downgrade(s), ascii));
    });
    ascii
}

/// `length` of a shared string: O(1) for the ASCII strings that dominate.
pub(crate) fn utf16_len_rc(s: &std::rc::Rc<str>) -> usize {
    if string_is_ascii(s) {
        s.len()
    } else {
        utf16_len(s)
    }
}

/// The UTF-16 code unit at `index`, surrogate halves included, for a shared
/// string: an ASCII string is indexed by byte.
pub(crate) fn utf16_unit_at_rc(s: &std::rc::Rc<str>, index: usize) -> Option<u16> {
    if string_is_ascii(s) {
        return s.as_bytes().get(index).map(|b| *b as u16);
    }
    s.encode_utf16().nth(index)
}

/// The character that starts at UTF-16 unit `index`, for a shared string, with
/// the same `None`-inside-a-pair rule as `utf16_char_at`.
pub(crate) fn utf16_char_at_rc(s: &std::rc::Rc<str>, index: usize) -> Option<String> {
    if string_is_ascii(s) {
        return s.as_bytes().get(index).map(|b| (*b as char).to_string());
    }
    utf16_char_at(s, index)
}

/// UTF-16 units `[from, to)` of a shared string, with the same clamping as
/// `utf16_slice`. An ASCII string is cut by byte, which is one slice instead of
/// a walk from the start of the string: a tokenizer slicing a 150 kB file per
/// field would otherwise be O(n²).
pub(crate) fn utf16_slice_rc(s: &std::rc::Rc<str>, from: usize, to: usize) -> String {
    if string_is_ascii(s) {
        let from = from.min(s.len());
        let to = to.min(s.len()).max(from);
        return s[from..to].to_string();
    }
    utf16_slice(s, from, to)
}

/// `codePointAt` on a shared string: for ASCII the unit is the code point.
pub(crate) fn utf16_code_point_at_rc(s: &std::rc::Rc<str>, index: usize) -> Option<u32> {
    if string_is_ascii(s) {
        return s.as_bytes().get(index).map(|b| *b as u32);
    }
    utf16_code_point_at(s, index)
}

/// The character that starts at UTF-16 unit `index`.
///
/// JS would return a lone surrogate for the second half of a pair; a Rust
/// `String` cannot hold one, so a unit inside a pair has no character and
/// yields `None` (the pair's character is returned at its first unit).
pub(crate) fn utf16_char_at(s: &str, index: usize) -> Option<String> {
    let mut pos = 0;
    for ch in s.chars() {
        if pos == index {
            return Some(ch.to_string());
        }
        pos += ch.len_utf16();
        if pos > index {
            return None;
        }
    }
    None
}

/// The UTF-16 code unit at `index`, surrogate halves included.
pub(crate) fn utf16_unit_at(s: &str, index: usize) -> Option<u16> {
    s.encode_utf16().nth(index)
}

/// The code point starting at unit `index`; at a low surrogate half its own
/// unit value, which is what `codePointAt` returns.
pub(crate) fn utf16_code_point_at(s: &str, index: usize) -> Option<u32> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let unit = *units.get(index)?;
    if (0xD800..0xDC00).contains(&unit) {
        if let Some(&low) = units.get(index + 1) {
            if (0xDC00..0xE000).contains(&low) {
                return Some(
                    0x10000 + ((unit as u32 - 0xD800) << 10) + (low as u32 - 0xDC00),
                );
            }
        }
    }
    Some(unit as u32)
}

/// UTF-16 units `[from, to)` of `s`, clamped outwards to character boundaries:
/// a cut inside a surrogate pair drops that character rather than yielding half
/// of it.
pub(crate) fn utf16_slice(s: &str, from: usize, to: usize) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for ch in s.chars() {
        let (start, end) = (pos, pos + ch.len_utf16());
        pos = end;
        if end <= from {
            continue;
        }
        if start >= to {
            break;
        }
        if start < from || end > to {
            continue;
        }
        out.push(ch);
    }
    out
}

/// The UTF-16 offset of the character at `char_index`: the regex engine indexes
/// characters, JS reports code units.
pub(crate) fn utf16_offset(s: &str, char_index: usize) -> usize {
    s.chars().take(char_index).map(char::len_utf16).sum()
}

/// Characters `from..to` of `s`, clamped: the regex engine's own index space, so
/// every match span is turned into text through this.
pub(crate) fn chars_slice(s: &str, from: usize, to: usize) -> String {
    s.chars().skip(from).take(to.saturating_sub(from)).collect()
}

/// Whether `v` is a regex: the marker the parser's literals and the `RegExp`
/// constructor both set.
pub(crate) fn is_regexp(v: &Value) -> bool {
    matches!(v, Value::Object(o) if matches!(o.borrow().get("__isRegExp"), Some(Value::Bool(true))))
}

/// A pattern's `(source, flags)`: a regex contributes its own, anything else is
/// its own text with no flags (JS builds `/text/` from it).
pub(crate) fn regex_source_and_flags(pattern: &Value) -> (String, String) {
    if let Value::Object(o) = pattern {
        let b = o.borrow();
        if matches!(b.get("__isRegExp"), Some(Value::Bool(true))) {
            return (
                b.get("source").map(|v| v.to_string()).unwrap_or_default(),
                b.get("flags").map(|v| v.to_string()).unwrap_or_default(),
            );
        }
    }
    (pattern.to_string(), String::new())
}

/// Character index holding a UTF-16 unit offset: `lastIndex` is in units, the
/// engine counts characters. An offset inside a surrogate pair rounds down to
/// the pair's start, and one past the end gives the character count.
pub(crate) fn char_index_of_utf16(s: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in s.chars().enumerate() {
        if seen + c.len_utf16() > units {
            return i;
        }
        seen += c.len_utf16();
    }
    s.chars().count()
}

/// A regex object's `lastIndex` in UTF-16 units (`exec`, `test` and `match`
/// share this state; a missing property reads as 0).
pub(crate) fn last_index_of(re: &Rc<RefCell<Object>>) -> f64 {
    re.borrow()
        .get("lastIndex")
        .map(|v| v.to_number())
        .unwrap_or(0.0)
        .max(0.0)
}

pub(crate) fn set_last_index(re: &Rc<RefCell<Object>>, units: f64) {
    re.borrow_mut().set("lastIndex", Value::Number(units));
}

/// Where a scan of `text` starts for a regex object: `lastIndex` (UTF-16 units)
/// when the caller is stateful, so `exec`, `replace` and `matchAll` share one
/// rule. `None` means `lastIndex` is past the end — a miss, not a scan from the
/// end (otherwise `$` would match there).
pub(crate) fn scan_start(re: &Rc<RefCell<Object>>, text: &str, use_last_index: bool) -> Option<usize> {
    if !use_last_index {
        return Some(0);
    }
    let units = last_index_of(re);
    if units > utf16_len(text) as f64 {
        return None;
    }
    Some(char_index_of_utf16(text, units as usize))
}

/// `String.prototype.replace` driven by a regex object, state and all: a sticky
/// regex starts at `lastIndex` and moves it past the match it replaced (0 on a
/// miss, including one set past the end), a global scan restarts at 0 and leaves
/// it at 0, and a plain regex neither reads nor writes it.
pub(crate) fn regex_replace(
    re: &Rc<RefCell<Object>>,
    src: &str,
    flags: &str,
    text: &str,
    replacer: impl FnMut(&crate::regex::Match) -> String,
) -> String {
    let sticky = flags.contains('y') && !flags.contains('g');
    let (out, last_end) = match scan_start(re, text, sticky) {
        None => (text.to_string(), None),
        Some(from) => crate::regex::replace_with_flags(src, flags, text, from, replacer),
    };
    if flags.contains('g') || flags.contains('y') {
        let next = match last_end {
            Some(end) if sticky => utf16_offset(text, end) as f64,
            _ => 0.0,
        };
        set_last_index(re, next);
    }
    out
}

/// `RegExp.prototype.exec`/`test` for a regex object, state and all: with `g`
/// the scan starts at `lastIndex` (UTF-16 units), the match's end is written
/// back into it, and a miss resets it to 0. Without `g` `lastIndex` is neither
/// read nor written — JS only advances it for a stateful regex.
pub(crate) fn regex_exec(
    re: &Rc<RefCell<Object>>,
    src: &str,
    flags: &str,
    text: &str,
    is_test: bool,
) -> Value {
    // `g` and `y` both make matching stateful: the scan starts at `lastIndex`,
    // and the match's end goes back into it (`y` additionally insists the match
    // begins exactly there, which `find_from` enforces).
    let global = flags.contains('g') || flags.contains('y');
    let hit = scan_start(re, text, global).and_then(|from| {
        crate::regex::find_from(src, flags, text, from, false)
            .into_iter()
            .next()
    });
    if global {
        let next = match &hit {
            Some(m) => utf16_offset(text, m.end) as f64,
            None => 0.0,
        };
        set_last_index(re, next);
    }
    if is_test {
        return Value::Bool(hit.is_some());
    }
    match hit {
        Some(m) => match_array(text, &m),
        None => Value::Null,
    }
}

/// The array `RegExp.exec` (and a non-global `String.prototype.match`) returns:
/// the whole match, its groups, then `index`, `input` and the named `groups`,
/// with the offset in UTF-16 units as JS reports it.
pub(crate) fn match_array(s: &str, m: &crate::regex::Match) -> Value {
    let mut items = vec![Value::string(chars_slice(s, m.start, m.end))];
    for g in &m.groups {
        items.push(match g {
            Some((a, b)) => Value::string(chars_slice(s, *a, *b)),
            None => Value::Undefined,
        });
    }
    let arr = Value::array(items);
    if let Value::Object(o) = &arr {
        let mut o = o.borrow_mut();
        o.set("index", Value::Number(utf16_offset(s, m.start) as f64));
        o.set("input", Value::string(s.to_string()));
        if let Some(groups) = named_groups(s, m) {
            o.set("groups", groups);
        }
    }
    arr
}

/// The `groups` object a match reports for its named captures, or `None` when
/// the pattern names none: the shape both `exec`'s result and the last argument
/// of a replacement function take. An unmatched name is `undefined`.
pub(crate) fn named_groups(s: &str, m: &crate::regex::Match) -> Option<Value> {
    if !m.names.iter().any(|n| n.is_some()) {
        return None;
    }
    let groups = Value::object();
    // The spec gives `groups` a null prototype, so `Object.getPrototypeOf` on it
    // is `null` while a plain object's is `Object.prototype`.
    groups.as_object().borrow_mut().proto = Some(Value::Null);
    if let Value::Object(g) = &groups {
        let mut g = g.borrow_mut();
        for (i, name) in m.names.iter().enumerate() {
            let Some(name) = name else { continue };
            let v = match m.groups.get(i).copied().flatten() {
                Some((a, b)) => Value::string(chars_slice(s, a, b)),
                None => Value::Undefined,
            };
            g.set(name, v);
        }
    }
    Some(groups)
}

/// The byte offset of the character containing UTF-16 unit `index` (the string's
/// length when the index is at or past its end).
pub(crate) fn utf16_to_byte(s: &str, index: usize) -> usize {
    let mut pos = 0;
    for (byte, ch) in s.char_indices() {
        if pos + ch.len_utf16() > index {
            return byte;
        }
        pos += ch.len_utf16();
    }
    s.len()
}

pub(crate) fn string_prop(s: &Rc<str>, key: &str) -> Value {
    match key {
        "length" => Value::Number(utf16_len(s) as f64),
        _ => Value::Undefined,
    }
}

impl Value {
    pub fn as_object(&self) -> &Rc<RefCell<Object>> {
        match self {
            Value::Object(o) => o,
            _ => panic!("not an object"),
        }
    }
}

pub(crate) fn percent_decode(s: &str) -> String {
    // Minimal application/x-www-form-urlencoded decoding.
    let mut out = String::new();
    let bytes = s.replace('+', " ");
    let mut chars = bytes.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let h = chars.next();
            let l = chars.next();
            if let (Some(h), Some(l)) = (h, l) {
                if let Ok(n) = u8::from_str_radix(&format!("{}{}", h, l), 16) { out.push(n as char); continue; }
            }
        }
        out.push(c);
    }
    out
}

pub(crate) fn value_eq(a: &Value, b: &Value) -> bool { a.strict_eq(b) }
