//! Parse a stylesheet from CSS text. Aborts a rule on malformed input and
//! continues with the next, rather than failing the whole sheet.

use crate::selector::{AttrOp, AttrSelector, Combinator, Compound, Selector};
use crate::stylesheet::{Declaration, MediaQuery, Rule, Stylesheet};

/// Cascade-layer bookkeeping: every named layer keeps one index for the whole
/// sheet, so a layer reopened later stays where it first appeared, and an
/// anonymous layer takes a fresh one.
#[derive(Default)]
struct Layers {
    ids: std::collections::HashMap<String, u32>,
    next: u32,
}

impl Layers {
    fn named(&mut self, name: &str) -> u32 {
        let key = name.trim().to_ascii_lowercase();
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        self.next += 1;
        let id = self.next;
        self.ids.insert(key, id);
        id
    }

    fn anonymous(&mut self) -> u32 {
        self.next += 1;
        self.next
    }
}
use crate::tokenizer::{tokenize, CssToken};
use crate::value::parse_value;

/// Parse CSS source into a [`Stylesheet`].
pub fn parse_stylesheet(input: &str) -> Stylesheet {
    let tokens = tokenize(input);
    let mut rules = Vec::new();
    let mut keyframes = std::collections::HashMap::new();
    let mut layers = Layers::default();
    let mut i = 0;
    // Unlayered rules win over every layer; `u32::MAX` marks them.
    parse_rules(
        &tokens,
        &mut i,
        None,
        &mut rules,
        &mut keyframes,
        u32::MAX,
        &mut layers,
    );
    Stylesheet { rules, keyframes }
}

/// Parse a @keyframes block body into (offset%, declarations).
fn parse_keyframes(tokens: &[CssToken], i: &mut usize, name: String, out: &mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>) {
    let mut frames = Vec::new();
    loop {
        // Skip the whitespace between frames; the block ends at its own `}`.
        while *i < tokens.len() && tokens[*i] == CssToken::Whitespace {
            *i += 1;
        }
        if *i >= tokens.len()
            || tokens[*i] == CssToken::Delim('}')
            || tokens[*i] == CssToken::Eof
        {
            break;
        }
        // Frame selector: `0%`, `from`, `to`, or a list of them (`0%, 50%`).
        let mut sel = String::new();
        while *i < tokens.len()
            && tokens[*i] != CssToken::Delim('{')
            && tokens[*i] != CssToken::Delim('}')
            && tokens[*i] != CssToken::Eof
        {
            push_token_text(&mut sel, &tokens[*i]);
            *i += 1;
        }
        if *i >= tokens.len() || tokens[*i] != CssToken::Delim('{') {
            break;
        }
        *i += 1; // '{'
        let mut decl_tokens = Vec::new();
        while *i < tokens.len()
            && tokens[*i] != CssToken::Delim('}')
            && tokens[*i] != CssToken::Eof
        {
            decl_tokens.push(tokens[*i].clone());
            *i += 1;
        }
        if *i < tokens.len() && tokens[*i] == CssToken::Delim('}') {
            *i += 1;
        }
        let decls = parse_declarations(&decl_tokens);
        for part in sel.split(',') {
            let offset = frame_offset(part.trim());
            frames.push((offset, decls.clone()));
        }
    }
    if !name.is_empty() {
        out.insert(name, frames);
    }
}

/// The percentage of a keyframe selector: `from` = 0, `to` = 100, `50%` = 50.
fn frame_offset(selector: &str) -> f32 {
    if selector.eq_ignore_ascii_case("from") {
        0.0
    } else if selector.eq_ignore_ascii_case("to") {
        100.0
    } else {
        selector
            .strip_suffix('%')
            .unwrap_or(selector)
            .trim()
            .parse()
            .unwrap_or(0.0)
    }
}

/// Parse a run of rules until EOF or a closing brace (when inside a block).
/// Parse a declaration block that may contain nested rules.
fn parse_block_body(tokens: &[CssToken], parent: &[Selector], media: Option<Vec<MediaQuery>>, rules: &mut Vec<Rule>, keyframes: &mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>, layer: u32) {
    // Split top-level by ';' into segments; a segment containing '{' is a nested rule.
    let mut seg: Vec<CssToken> = Vec::new();
    let mut segs: Vec<Vec<CssToken>> = Vec::new();
    let mut depth = 0i32;
    for t in tokens {
        match t {
            CssToken::Delim('{') => { depth += 1; seg.push(t.clone()); }
            CssToken::Delim('}') => { depth -= 1; seg.push(t.clone()); }
            CssToken::Delim(';') if depth == 0 => { segs.push(std::mem::take(&mut seg)); }
            _ => seg.push(t.clone()),
        }
    }
    if !seg.is_empty() { segs.push(seg); }
    let mut decl_tokens: Vec<CssToken> = Vec::new();
    for seg in segs {
        if seg.iter().any(|t| *t == CssToken::Delim('{')) {
            // nested rule: prelude up to '{', body inside
            let mut prelude = String::new();
            let mut k = 0;
            while k < seg.len() && seg[k] != CssToken::Delim('{') { push_token_text(&mut prelude, &seg[k]); k += 1; }
            // inner body (strip outer braces)
            let inner: Vec<CssToken> = seg[k+1..].iter().filter(|t| **t != CssToken::Delim('}')).cloned().collect();
            let nested_sel = parse_selector_list(&prelude);
            // prepend parent selectors (descendant)
            let mut combined = Vec::new();
            for p in parent {
                for n in &nested_sel {
                    let mut comps = p.compounds.clone();
                    comps.extend(n.compounds.clone());
                    let mut combs = p.combinators.clone();
                    if !combs.is_empty() { combs.push(Combinator::Descendant); }
                    while combs.len() + 1 < comps.len() { combs.push(Combinator::Descendant); }
                    combined.push(Selector { compounds: comps, combinators: combs });
                }
            }
            parse_block_body(&inner, &combined, media.clone(), rules, keyframes, layer);
        } else {
            decl_tokens.extend(seg);
            decl_tokens.push(CssToken::Delim(';'));
        }
    }
    let declarations = parse_declarations(&decl_tokens);
    if !parent.is_empty() && !declarations.is_empty() {
        rules.push(Rule { selectors: parent.to_vec(), declarations, media, layer });
    }
}

fn parse_rules(
    tokens: &[CssToken],
    i: &mut usize,
    media: Option<Vec<MediaQuery>>,
    rules: &mut Vec<Rule>,
    keyframes: &mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>,
    layer: u32,
    layers: &mut Layers,
) {
    while *i < tokens.len() && tokens[*i] != CssToken::Eof {
        // Skip leading whitespace between rules.
        while *i < tokens.len() && tokens[*i] == CssToken::Whitespace {
            *i += 1;
        }
        if *i >= tokens.len() || tokens[*i] == CssToken::Eof {
            break;
        }
        // Detect at-rules.
        if tokens[*i] == CssToken::Delim('@') {
            // Read the at-rule prelude up to its block or, for a statement
            // at-rule (`@layer a, b;`, `@import …`), up to the semicolon.
            let mut prelude = String::new();
            *i += 1;
            while *i < tokens.len()
                && tokens[*i] != CssToken::Delim('{')
                && tokens[*i] != CssToken::Delim(';')
                && tokens[*i] != CssToken::Eof
            {
                push_token_text(&mut prelude, &tokens[*i]);
                *i += 1;
            }
            // A statement at-rule has no block. `@layer a, b;` fixes the order
            // of the layers named there; everything else (`@import`,
            // `@charset`, `@namespace`) has no effect on this engine.
            if *i < tokens.len() && tokens[*i] == CssToken::Delim(';') {
                *i += 1;
                let trimmed = prelude.trim();
                if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("layer") {
                    for name in trimmed[5..].split(',') {
                        let name = name.trim();
                        if !name.is_empty() {
                            layers.named(name);
                        }
                    }
                }
                continue;
            }
            if *i < tokens.len() && tokens[*i] == CssToken::Delim('{') {
                *i += 1; // consume '{'
                let trimmed = prelude.trim();
                let pl = trimmed.to_ascii_lowercase();
                if pl.starts_with("media") {
                    // Nested queries accumulate: every enclosing @media must match.
                    let mut queries = media.clone().unwrap_or_default();
                    queries.push(parse_media_query(trimmed));
                    parse_rules(tokens, i, Some(queries), rules, keyframes, layer, layers);
                } else if pl.starts_with("keyframes") || pl.starts_with("-webkit-keyframes") {
                    let name = trimmed.splitn(2, char::is_whitespace).nth(1).unwrap_or("").trim().to_string();
                    parse_keyframes(tokens, i, name, keyframes);
                } else if pl.starts_with("layer") {
                    let name = trimmed.get(5..).unwrap_or("").trim();
                    let idx = if name.is_empty() {
                        layers.anonymous()
                    } else {
                        layers.named(name)
                    };
                    parse_rules(tokens, i, media.clone(), rules, keyframes, idx, layers);
                } else if pl.starts_with("supports") {
                    // Ask the engine what it implements instead of assuming yes.
                    let condition = trimmed.get(8..).unwrap_or("");
                    if crate::supports::evaluate(condition) {
                        parse_rules(tokens, i, media.clone(), rules, keyframes, layer, layers);
                    } else {
                        skip_block(tokens, i);
                    }
                } else if pl.starts_with("theme") {
                    // Tailwind v4 `@theme`: design tokens are custom properties
                    // that apply to :root. Parse the body as a :root rule so
                    // `var(--token)` references resolve.
                    let mut body_tokens: Vec<CssToken> = Vec::new();
                    let mut depth = 0i32;
                    while *i < tokens.len() {
                        if tokens[*i] == CssToken::Delim('{') {
                            depth += 1;
                            body_tokens.push(tokens[*i].clone());
                            *i += 1;
                            continue;
                        }
                        if tokens[*i] == CssToken::Delim('}') {
                            if depth == 0 { *i += 1; break; }
                            depth -= 1;
                            body_tokens.push(tokens[*i].clone());
                            *i += 1;
                            continue;
                        }
                        if tokens[*i] == CssToken::Eof { break; }
                        body_tokens.push(tokens[*i].clone());
                        *i += 1;
                    }
                    let selectors = parse_selector_list(":root");
                    parse_block_body(&body_tokens, &selectors, media.clone(), rules, keyframes, layer);
                } else {
                    // Unsupported at-rule: skip its block.
                    skip_block(tokens, i);
                }
                if *i < tokens.len() && tokens[*i] == CssToken::Delim('}') {
                    *i += 1;
                }
            }
            continue;
        }

        // Collect selector text up to '{'.
        let mut selector_text = String::new();
        while *i < tokens.len() && tokens[*i] != CssToken::Delim('{') {
            if tokens[*i] == CssToken::Eof || tokens[*i] == CssToken::Delim('}') {
                break;
            }
            push_token_text(&mut selector_text, &tokens[*i]);
            *i += 1;
        }
        if *i >= tokens.len() || tokens[*i] != CssToken::Delim('{') {
            break;
        }
        *i += 1; // consume '{'

        // Read the block body with balanced braces (supports nesting).
        let mut body_tokens: Vec<CssToken> = Vec::new();
        let mut depth = 0i32;
        while *i < tokens.len() {
            if tokens[*i] == CssToken::Delim('{') { depth += 1; if depth > 0 { body_tokens.push(tokens[*i].clone()); *i += 1; continue; } }
            if tokens[*i] == CssToken::Delim('}') {
                if depth == 0 { *i += 1; break; }
                depth -= 1;
                body_tokens.push(tokens[*i].clone());
                *i += 1;
                continue;
            }
            if tokens[*i] == CssToken::Eof { break; }
            body_tokens.push(tokens[*i].clone());
            *i += 1;
        }

        let selectors = parse_selector_list(&selector_text);
        parse_block_body(&body_tokens, &selectors, media.clone(), rules, keyframes, layer);
    }
}

fn skip_block(tokens: &[CssToken], i: &mut usize) {
    let mut depth = 1;
    while *i < tokens.len() && depth > 0 {
        match tokens[*i] {
            CssToken::Delim('{') => depth += 1,
            CssToken::Delim('}') => depth -= 1,
            CssToken::Eof => break,
            _ => {}
        }
        *i += 1;
    }
}

/// Parse a media query prelude like `@media (min-width: 600px)`.
fn parse_media_query(prelude: &str) -> crate::stylesheet::MediaQuery {
    let mut mq = MediaQuery::default();
    let normalized: String = prelude.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = normalized.to_ascii_lowercase();

    // The medium: the first word of the query, before `and` or a feature.
    let head = lower.strip_prefix("media").unwrap_or(&lower).trim();
    let head_end = head.find(|c: char| c == '(' || c == ':').unwrap_or(head.len());
    let medium = head[..head_end]
        .split("and")
        .next()
        .unwrap_or("")
        .trim();
    if matches!(medium, "screen" | "print" | "all") {
        mq.media_type = Some(medium.to_string());
    }

    // Legacy syntax: (min-width: 600px) / (max-height: 40em).
    mq.min_width = feature_length(&normalized, &lower, "min-width");
    mq.max_width = feature_length(&normalized, &lower, "max-width");
    mq.min_height = feature_length(&normalized, &lower, "min-height");
    mq.max_height = feature_length(&normalized, &lower, "max-height");

    // Media Queries Level 4 range syntax, emitted by Tailwind v4:
    // (width >= 48rem) / (height < 40rem).
    for (op, feature) in [(">=", "width"), (">", "width")] {
        if mq.min_width.is_none() {
            mq.min_width = range_length(&normalized, &lower, feature, op);
        }
    }
    for (op, feature) in [("<=", "width"), ("<", "width")] {
        if mq.max_width.is_none() {
            mq.max_width = range_length(&normalized, &lower, feature, op);
        }
    }
    for (op, feature) in [(">=", "height"), (">", "height")] {
        if mq.min_height.is_none() {
            mq.min_height = range_length(&normalized, &lower, feature, op);
        }
    }
    for (op, feature) in [("<=", "height"), ("<", "height")] {
        if mq.max_height.is_none() {
            mq.max_height = range_length(&normalized, &lower, feature, op);
        }
    }

    mq.orientation = if lower.contains("(orientation:landscape)") {
        Some(1)
    } else if lower.contains("(orientation:portrait)") {
        Some(2)
    } else {
        None
    };
    mq.prefers_color_scheme = if lower.contains("(prefers-color-scheme:dark)") {
        Some(2)
    } else if lower.contains("(prefers-color-scheme:light)") {
        Some(1)
    } else {
        None
    };
    mq.prefers_reduced_motion = if lower.contains("(prefers-reduced-motion:reduce)") {
        Some(1)
    } else if lower.contains("(prefers-reduced-motion:no-preference)") {
        Some(2)
    } else {
        None
    };
    mq
}

/// Whether a `matchMedia` query list matches a device context.
///
/// This is the same parse the stylesheet cascade uses, so a page gets one
/// answer from `@media` and from `matchMedia`. A query whose features this
/// parser does not know never matches, as an unknown feature does not in a
/// browser; a comma-separated list matches when any one query does.
pub fn media_query_matches(query: &str, ctx: &crate::stylesheet::MediaContext) -> bool {
    query.split(',').any(|part| {
        let parsed = parse_media_query(part);
        let known = parsed.media_type.is_some()
            || parsed.min_width.is_some()
            || parsed.max_width.is_some()
            || parsed.min_height.is_some()
            || parsed.max_height.is_some()
            || parsed.orientation.is_some()
            || parsed.prefers_color_scheme.is_some()
            || parsed.prefers_reduced_motion.is_some();
        known && parsed.matches_media(ctx)
    })
}

/// Read `(feature: value)` from a whitespace-stripped media query.
fn feature_length(normalized: &str, lower: &str, feature: &str) -> Option<f32> {
    let needle = format!("({feature}:");
    let idx = lower.find(&needle)?;
    let rest = &normalized[idx + needle.len()..];
    parse_px(rest.split(')').next().unwrap_or(rest))
}

/// Read `(feature>=value)` / `(feature<value)` (Media Queries Level 4).
fn range_length(normalized: &str, lower: &str, feature: &str, op: &str) -> Option<f32> {
    let needle = format!("({feature}{op}");
    let idx = lower.find(&needle)?;
    let rest = &normalized[idx + needle.len()..];
    parse_px(rest.split(')').next().unwrap_or(rest))
}

fn parse_px(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(v) = s.strip_suffix("px") {
        return v.trim().parse().ok();
    }
    // Root font size is 16px (rem) in this engine.
    if let Some(v) = s.strip_suffix("rem").or_else(|| s.strip_suffix("em")) {
        return v.trim().parse::<f32>().ok().map(|n| n * 16.0);
    }
    s.parse().ok()
}

fn push_token_text(out: &mut String, token: &CssToken) {
    match token {
        CssToken::Ident(s) => {
            // Whitespace tokens already carry the only separators that existed in
            // the source, so identifiers must not introduce spaces of their own
            // (that would corrupt escaped class names like `md\:block`).
            out.push_str(s);
        }
        CssToken::Hash(s) => {
            out.push('#');
            out.push_str(s);
        }
        CssToken::Delim(c) => out.push(*c),
        CssToken::Whitespace => out.push(' '),
        CssToken::Number(s) | CssToken::Dimension(s) => out.push_str(s),
        CssToken::Eof => {}
    }
}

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
                i += 1;
                let mut pseudo = read_css_name(&chars, &mut i);
                // `read_css_name` stops at `.`, `#`, `:` and `[`, so a
                // functional pseudo-class with a compound argument
                // (`:not(.active)`) would be cut at `not(` and its argument
                // reparsed as a class of this compound. Consume the balanced
                // argument list so `:nth-child(2)` and `:not(...)` arrive whole.
                if pseudo.ends_with('(') {
                    let mut depth = 1usize;
                    while i < chars.len() && depth > 0 {
                        let c = chars[i];
                        i += 1;
                        match c {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        pseudo.push(c);
                    }
                }
                if !pseudo.is_empty() {
                    // Lowercase the pseudo-class name only: a class name inside
                    // `:not(.Café)` stays case-sensitive.
                    let lowered = match pseudo.find('(') {
                        Some(open) => {
                            format!("{}{}", pseudo[..open].to_ascii_lowercase(), &pseudo[open..])
                        }
                        None => pseudo.to_ascii_lowercase(),
                    };
                    comp.pseudos.push(lowered);
                }
            }
            '[' => {
                i += 1;
                let start = i;
                while i < chars.len()
                    && !matches!(chars[i], ']' | '=' | '~' | '|' | '^' | '$' | '*')
                {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect::<String>().trim().to_string();
                // The operator: `=` alone, or one of `~= |= ^= $= *=`.
                let mut op = AttrOp::Present;
                if i < chars.len() && chars[i] != ']' {
                    if chars[i] == '=' {
                        op = AttrOp::Equals;
                        i += 1;
                    } else if i + 1 < chars.len() && chars[i + 1] == '=' {
                        op = match chars[i] {
                            '~' => AttrOp::Includes,
                            '|' => AttrOp::DashMatch,
                            '^' => AttrOp::Prefix,
                            '$' => AttrOp::Suffix,
                            '*' => AttrOp::Substring,
                            _ => AttrOp::Present,
                        };
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                // `None` = no operator, i.e. a presence selector. `Some("")` is a
                // real empty value (`[attr=""]`), which must stay distinct.
                let mut value: Option<String> = None;
                if op != AttrOp::Present {
                    while i < chars.len() && chars[i].is_whitespace() {
                        i += 1;
                    }
                    let quote = if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                        let q = chars[i];
                        i += 1;
                        Some(q)
                    } else {
                        None
                    };
                    let vstart = i;
                    while i < chars.len() && chars[i] != ']' && Some(chars[i]) != quote {
                        i += 1;
                    }
                    let v: String = chars[vstart..i].iter().collect();
                    if quote.is_some() && i < chars.len() {
                        i += 1;
                    }
                    value = Some(v);
                }
                // A trailing `i` (or `s`) flag, as in `[data-x="a" i]`.
                let mut case_insensitive = false;
                while i < chars.len() && chars[i] != ']' {
                    match chars[i] {
                        'i' | 'I' => case_insensitive = true,
                        's' | 'S' => case_insensitive = false,
                        _ => {}
                    }
                    i += 1;
                }
                if i < chars.len() && chars[i] == ']' {
                    i += 1;
                }
                if !name.is_empty() {
                    comp.attrs.push(AttrSelector {
                        name,
                        op,
                        value,
                        case_insensitive,
                    });
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    Some(comp)
}

/// Parse a `style="..."` attribute's declarations (for the cascade).
pub fn parse_inline_style(text: &str) -> Vec<Declaration> {
    let tokens = tokenize(text);
    parse_declarations(&tokens)
}

/// Parse declarations separated by ';'.
fn parse_declarations(tokens: &[CssToken]) -> Vec<Declaration> {
    let mut decls = Vec::new();
    let mut current: Vec<CssToken> = Vec::new();
    let flush = |current: &mut Vec<CssToken>, decls: &mut Vec<Declaration>| {
        if let Some(d) = parse_one_declaration(current) {
            decls.push(d);
        }
        current.clear();
    };
    for t in tokens {
        if *t == CssToken::Delim(';') {
            flush(&mut current, &mut decls);
        } else {
            current.push(t.clone());
        }
    }
    flush(&mut current, &mut decls);
    decls
}

fn parse_one_declaration(tokens: &[CssToken]) -> Option<Declaration> {
    // name ':' value — ignore surrounding whitespace.
    let colon = tokens.iter().position(|t| *t == CssToken::Delim(':'))?;
    let name_tokens = &tokens[..colon];
    let value_tokens = &tokens[colon + 1..];
    let mut value_str = tokens_to_value_string(value_tokens);
    // Detect trailing !important.
    let mut important = false;
    if let Some(idx) = value_str.to_ascii_lowercase().rfind("!important") {
        important = true;
        value_str.truncate(idx);
    }
    // Custom property? name is an identifier starting with "--".
    if let Some(CssToken::Ident(ident)) = name_tokens.iter().find(|t| matches!(t, CssToken::Ident(_))) {
        if ident.starts_with("--") {
            return Some(Declaration {
                name: ident.clone(),
                value: crate::value::Value::Raw(value_str.trim().to_string()),
                important,
            });
        }
    }
    let name = name_tokens
        .iter()
        .find_map(|t| match t {
            CssToken::Ident(s) => Some(s.clone()),
            _ => None,
        })?;
    let value = parse_value(&value_str)?;
    Some(Declaration { name, value, important })
}

fn tokens_to_value_string(tokens: &[CssToken]) -> String {
    let mut s = String::new();
    for t in tokens {
        match t {
            CssToken::Ident(v) => s.push_str(v),
            CssToken::Hash(v) => {
                s.push('#');
                s.push_str(v);
            }
            CssToken::Number(v) | CssToken::Dimension(v) => s.push_str(v),
            CssToken::Delim(c) => s.push(*c),
            CssToken::Whitespace => s.push(' '),
            CssToken::Eof => {}
        }
    }
    s.trim().to_string()
}