//! Parse a stylesheet from CSS text. Aborts a rule on malformed input and
//! continues with the next, rather than failing the whole sheet.

use crate::selector::{Combinator, Compound, Selector};
use crate::stylesheet::{Declaration, Rule, Stylesheet};
use crate::tokenizer::{tokenize, CssToken};
use crate::value::parse_value;

/// Parse CSS source into a [`Stylesheet`].
pub fn parse_stylesheet(input: &str) -> Stylesheet {
    let tokens = tokenize(input);
    let mut rules = Vec::new();
    let mut keyframes = std::collections::HashMap::new();
    let mut i = 0;
    parse_rules(&tokens, &mut i, None, &mut rules, &mut keyframes, 0);
    Stylesheet { rules, keyframes }
}

/// Parse a @keyframes block body into (offset%, declarations).
fn parse_keyframes(tokens: &[CssToken], i: &mut usize, name: String, out: &mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>) {
    let mut frames = Vec::new();
    while *i < tokens.len() && tokens[*i] != CssToken::Delim('}') {
        // frame selector: "0%", "from", "to", "50%"
        let mut sel = String::new();
        while *i < tokens.len() && tokens[*i] != CssToken::Delim('{') {
            push_token_text(&mut sel, &tokens[*i]);
            *i += 1;
        }
        if *i >= tokens.len() || tokens[*i] != CssToken::Delim('{') { break; }
        *i += 1; // '{'
        let mut decl_tokens = Vec::new();
        while *i < tokens.len() && tokens[*i] != CssToken::Delim('}') {
            decl_tokens.push(tokens[*i].clone());
            *i += 1;
        }
        if *i < tokens.len() && tokens[*i] == CssToken::Delim('}') { *i += 1; }
        let offset = if sel.trim().eq_ignore_ascii_case("from") { 0.0 }
            else if sel.trim().eq_ignore_ascii_case("to") { 100.0 }
            else { sel.trim().strip_suffix('%').unwrap_or("0").parse().unwrap_or(0.0) };
        let decls = parse_declarations(&decl_tokens);
        frames.push((offset, decls));
    }
    if !name.is_empty() { out.insert(name, frames); }
}

/// Parse a run of rules until EOF or a closing brace (when inside a block).
/// Parse a declaration block that may contain nested rules.
fn parse_block_body(tokens: &[CssToken], parent: &[Selector], media: Option<crate::stylesheet::MediaQuery>, rules: &mut Vec<Rule>, keyframes: &mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>, layer: u32) {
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
    media: Option<crate::stylesheet::MediaQuery>,
    rules: &mut Vec<Rule>,
    keyframes: &mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>,
    layer: u32,
) {
    while *i < tokens.len() && tokens[*i] != CssToken::Eof {
        // Skip leading whitespace between rules.
        while *i < tokens.len() && tokens[*i] == CssToken::Whitespace {
            *i += 1;
        }
        if *i >= tokens.len() || tokens[*i] == CssToken::Eof {
            break;
        }
        // Detect @media blocks.
        if tokens[*i] == CssToken::Delim('@') {
            // Read the at-rule prelude up to '{'.
            let mut prelude = String::new();
            *i += 1;
            while *i < tokens.len() && tokens[*i] != CssToken::Delim('{') {
                push_token_text(&mut prelude, &tokens[*i]);
                *i += 1;
            }
            if *i < tokens.len() && tokens[*i] == CssToken::Delim('{') {
                *i += 1; // consume '{'
                let pl = prelude.trim().to_ascii_lowercase();
                if pl == "media" || pl.starts_with("media") {
                    let mq = parse_media_query(&prelude);
                    parse_rules(tokens, i, Some(mq), rules, keyframes, layer);
                } else if pl.starts_with("keyframes") || pl.starts_with("-webkit-keyframes") {
                    let name = prelude.trim().splitn(2, char::is_whitespace).nth(1).unwrap_or("").trim().to_string();
                    parse_keyframes(tokens, i, name, keyframes);
                } else if pl == "layer" || pl.starts_with("layer") {
                    let mut next = layer + 1;
                    if pl.starts_with("layer") && prelude.trim().len() > 5 {
                        // named layer; still just a new layer index
                    }
                    parse_rules(tokens, i, media.clone(), rules, keyframes, next);
                    next = layer;
                    let _ = next;
                } else if pl == "supports" || pl.starts_with("supports") {
                    // @supports: assume the condition holds, apply its rules.
                    parse_rules(tokens, i, media.clone(), rules, keyframes, layer);
                } else if pl == "theme" || pl.starts_with("theme") {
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
    let mut mq = crate::stylesheet::MediaQuery {
        min_width: None,
        max_width: None,
    };
    let normalized: String = prelude
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let lower = normalized.to_ascii_lowercase();
    // Legacy syntax: (min-width: 600px) / (max-width: 600px).
    if let Some(idx) = lower.find("(min-width:") {
        let rest = &normalized[idx + "(min-width:".len()..];
        let num = rest.split(')').next().unwrap_or(rest);
        mq.min_width = parse_px(num);
    }
    if let Some(idx) = lower.find("(max-width:") {
        let rest = &normalized[idx + "(max-width:".len()..];
        let num = rest.split(')').next().unwrap_or(rest);
        mq.max_width = parse_px(num);
    }
    // Media Queries Level 4 range syntax, emitted by Tailwind v4:
    // (width >= 48rem) / (width < 40rem).
    if mq.min_width.is_none() {
        for op in [">=", ">"] {
            if let Some(idx) = lower.find(&format!("(width{op}")) {
                let rest = &normalized[idx + format!("(width{op}").len()..];
                let num = rest.split(')').next().unwrap_or(rest);
                mq.min_width = parse_px(num);
                break;
            }
        }
    }
    if mq.max_width.is_none() {
        for op in ["<=", "<"] {
            if let Some(idx) = lower.find(&format!("(width{op}")) {
                let rest = &normalized[idx + format!("(width{op}").len()..];
                let num = rest.split(')').next().unwrap_or(rest);
                mq.max_width = parse_px(num);
                break;
            }
        }
    }
    mq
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
fn parse_selector_list(text: &str) -> Vec<Selector> {
    text.split(',')
        .map(str::trim)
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
        // read a compound until whitespace or combinator
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() || c == '>' || c == '+' || c == '~' {
                break;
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
                while i < chars.len() && chars[i] != ']' && chars[i] != '=' {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect::<String>().trim().to_string();
                // `None` = no `=`, i.e. a presence selector. `Some("")` is a
                // real empty value (`[attr=""]`), which must stay distinct.
                let value: Option<String> = if i < chars.len() && chars[i] == '=' {
                    i += 1;
                    let quote = if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                        let q = chars[i]; i += 1; Some(q)
                    } else { None };
                    let vstart = i;
                    while i < chars.len() && chars[i] != ']' && Some(chars[i]) != quote {
                        i += 1;
                    }
                    let v: String = chars[vstart..i].iter().collect();
                    if quote.is_some() && i < chars.len() { i += 1; }
                    Some(v)
                } else { None };
                if i < chars.len() && chars[i] == ']' { i += 1; }
                if !name.is_empty() { comp.attrs.push((name, value)); }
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