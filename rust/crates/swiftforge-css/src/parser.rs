//! Parse a stylesheet from CSS text. Aborts a rule on malformed input and
//! continues with the next, rather than failing the whole sheet.

use crate::selector::{Combinator, Selector};
use crate::stylesheet::{
    ContainerQuery, Declaration, FontFace, MediaQuery, RegisteredProperty, Rule, Stylesheet,
};

/// The at-rule nesting a rule inherits from its ancestors: the `@media` blocks
/// it sits in, the `@container` blocks it sits in, and the `@scope` root.
#[derive(Default, Clone)]
struct Nest {
    media: Option<Vec<MediaQuery>>,
    container: Option<Vec<ContainerQuery>>,
    scope: Option<Vec<Selector>>,
}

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
mod at_rules;
mod conditions;
mod selectors;

pub use conditions::{media_query_matches, parse_container_query};
pub use selectors::parse_selector;
pub(crate) use selectors::parse_selector_list;
use at_rules::parse_at_rule;

use crate::tokenizer::{tokenize, CssToken};
use crate::value::{parse_value, Value};

/// Parse CSS source into a [`Stylesheet`].
pub fn parse_stylesheet(input: &str) -> Stylesheet {
    let tokens = tokenize(input);
    let mut rules = Vec::new();
    let mut keyframes = std::collections::HashMap::new();
    let mut properties = std::collections::HashMap::new();
    let mut layers = Layers::default();
    let mut i = 0;
    // Unlayered rules win over every layer; `u32::MAX` marks them.
    let mut out = Sink {
        rules: &mut rules,
        keyframes: &mut keyframes,
        properties: &mut properties,
        layers: &mut layers,
        layer: u32::MAX,
    };
    parse_rules(&tokens, &mut i, &Nest::default(), &mut out);
    // `@font-face` carries no selector, so it is read in its own pass: the
    // cascade needs the declared families while it computes styles.
    let fonts = collect_font_faces(&tokens);
    Stylesheet { rules, keyframes, properties, fonts }
}

/// Every `@font-face` a stylesheet declares, keyed by the lowercased family.
///
/// Only a face at the top level is collected: one nested inside `@media` or
/// `@layer` is skipped, which is a stated limit of this engine rather than a
/// silent half-application (see `docs/standards/css.md`).
fn collect_font_faces(
    tokens: &[CssToken],
) -> std::collections::HashMap<String, FontFace> {
    let mut fonts = std::collections::HashMap::new();
    let mut i = 0;
    let mut depth = 0i32;
    while i < tokens.len() && tokens[i] != CssToken::Eof {
        match tokens[i] {
            CssToken::Delim('{') => depth += 1,
            CssToken::Delim('}') => depth -= 1,
            CssToken::Delim('@') if depth == 0 => {
                let mut j = i + 1;
                let mut name = String::new();
                while j < tokens.len()
                    && tokens[j] != CssToken::Delim('{')
                    && tokens[j] != CssToken::Delim(';')
                    && tokens[j] != CssToken::Eof
                {
                    push_token_text(&mut name, &tokens[j]);
                    j += 1;
                }
                if j < tokens.len() && tokens[j] == CssToken::Delim('{') {
                    j += 1; // consume '{'
                    let body = take_block_body(tokens, &mut j);
                    if name.trim().eq_ignore_ascii_case("font-face") {
                        if let Some(face) = parse_font_face(&body) {
                            fonts.insert(face.family.to_ascii_lowercase(), face);
                        }
                    }
                    i = j;
                    continue;
                }
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    fonts
}

/// Read one `@font-face` body: the family it declares and the source it names.
///
/// A face with no `font-family` declares nothing the cascade can honour, so it
/// is dropped rather than registered under an empty name.
fn parse_font_face(body: &[CssToken]) -> Option<FontFace> {
    let decls = parse_declarations(body);
    let family = decls
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case("font-family"))
        .map(|d| css_text(&d.value))
        .map(|s| s.trim_matches(|c| c == '"' || c == '\'').trim().to_string())
        .filter(|s| !s.is_empty())?;
    let src = decls
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case("src"))
        .map(|d| css_text(&d.value))
        .unwrap_or_default();
    Some(FontFace { family, src })
}

/// A declaration's value as CSS text, for descriptors the engine keeps as text.
fn css_text(value: &Value) -> String {
    match value {
        Value::Ident(s) | Value::Raw(s) => s.trim().to_string(),
        other => format!("{other:?}"),
    }
}

/// Where a parse puts what it reads: the rules, the named keyframes, the
/// registered properties and the layer indices — plus the layer the rules land
/// in.
///
/// One sink instead of five separate arguments keeps the recursive parser at
/// four, inside the five the guidelines prefer.
struct Sink<'a> {
    rules: &'a mut Vec<Rule>,
    keyframes: &'a mut std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>,
    properties: &'a mut std::collections::HashMap<String, RegisteredProperty>,
    layers: &'a mut Layers,
    layer: u32,
}

impl<'a> Sink<'a> {
    /// The same outputs, with the rules landing in `layer`.
    fn with_layer(&mut self, layer: u32) -> Sink<'_> {
        Sink {
            rules: &mut *self.rules,
            keyframes: &mut *self.keyframes,
            properties: &mut *self.properties,
            layers: &mut *self.layers,
            layer,
        }
    }
}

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
/// Parse a declaration block that may contain nested rules.
fn parse_block_body(tokens: &[CssToken], parent: &[Selector], nest: &Nest, out: &mut Sink<'_>) {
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
                                parse_block_body(&inner, &combined, nest, out);
        } else {
            decl_tokens.extend(seg);
            decl_tokens.push(CssToken::Delim(';'));
        }
    }
    let declarations = parse_declarations(&decl_tokens);
    if !parent.is_empty() && !declarations.is_empty() {
        out.rules.push(Rule {
            selectors: parent.to_vec(),
            declarations,
            media: nest.media.clone(),
            layer: out.layer,
            container: nest.container.clone(),
            scope: nest.scope.clone(),
        });
    }
}

/// Parse a run of rules until EOF or a closing brace (when inside a block).
fn parse_rules(tokens: &[CssToken], i: &mut usize, nest: &Nest, out: &mut Sink<'_>) {
    while *i < tokens.len() && tokens[*i] != CssToken::Eof {
        // Skip leading whitespace between rules.
        while *i < tokens.len() && tokens[*i] == CssToken::Whitespace {
            *i += 1;
        }
        if *i >= tokens.len() || tokens[*i] == CssToken::Eof {
            break;
        }
        // An at-rule reads its own prelude and its block; `parse_at_rule`
        // returns with the whole rule consumed.
        if tokens[*i] == CssToken::Delim('@') {
            parse_at_rule(tokens, i, nest, out);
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
        let body_tokens = take_block_body(tokens, i);
        let selectors = parse_selector_list(&selector_text);
        parse_block_body(&body_tokens, &selectors, nest, out);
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

/// Read a `{ … }` block body after the caller consumed the prelude and the
/// opening brace. The closing brace is consumed, not returned.
fn take_block_body(tokens: &[CssToken], i: &mut usize) -> Vec<CssToken> {
    let mut body: Vec<CssToken> = Vec::new();
    let mut depth = 0i32;
    while *i < tokens.len() {
        if tokens[*i] == CssToken::Delim('{') {
            depth += 1;
            body.push(tokens[*i].clone());
            *i += 1;
            continue;
        }
        if tokens[*i] == CssToken::Delim('}') {
            if depth == 0 {
                *i += 1;
                break;
            }
            depth -= 1;
            body.push(tokens[*i].clone());
            *i += 1;
            continue;
        }
        if tokens[*i] == CssToken::Eof {
            break;
        }
        body.push(tokens[*i].clone());
        *i += 1;
    }
    body
}

/// Parse the prelude of an `@scope` block: `(.card)` or `(.card, .panel)`.
///
/// `None` when the prelude carries a `to (…)` scope limit or anything else this
/// engine does not implement: the caller then skips the block, because applying
/// it would reach elements past the limit.
fn parse_scope_root(prelude: &str) -> Option<Vec<Selector>> {
    let text = prelude.trim();
    if !text.starts_with('(') {
        return None;
    }
    let mut depth = 0i32;
    let mut end = None;
    for (idx, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    if !text[end + 1..].trim().is_empty() {
        return None;
    }
    let roots = parse_selector_list(&text[1..end]);
    if roots.is_empty() {
        None
    } else {
        Some(roots)
    }
}

/// Read the descriptors of an `@property` block.
///
/// `inherits` defaults to true, as the spec says. `syntax` is kept as written
/// and is not enforced; `css.md` states that limit.
fn parse_registered_property(body: &[CssToken]) -> RegisteredProperty {
    let mut reg = RegisteredProperty {
        syntax: None,
        inherits: true,
        initial_value: None,
    };
    let mut text = String::new();
    for token in body {
        match token {
            CssToken::Delim(';') => {
                take_descriptor(&text, &mut reg);
                text.clear();
            }
            // A value that carries braces (`syntax: '<image>'` with a block) is
            // not a descriptor this engine reads; the braces are dropped, not
            // the descriptor.
            CssToken::Delim('{') | CssToken::Delim('}') => {}
            _ => push_token_text(&mut text, token),
        }
    }
    take_descriptor(&text, &mut reg);
    reg
}

fn take_descriptor(text: &str, reg: &mut RegisteredProperty) {
    let Some((name, value)) = text.split_once(':') else {
        return;
    };
    let name = name.trim().to_ascii_lowercase();
    let value = value.trim();
    match name.as_str() {
        "syntax" => reg.syntax = Some(value.to_string()),
        "inherits" => reg.inherits = !value.eq_ignore_ascii_case("false"),
        "initial-value" => reg.initial_value = Some(value.to_string()),
        _ => {}
    }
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

/// Parse a `style="..."` attribute's declarations (for the cascade).
pub fn parse_inline_style(text: &str) -> Vec<Declaration> {
    let tokens = tokenize(text);
    parse_declarations(&tokens)
}

/// Parse declarations separated by ';'.
fn parse_declarations(tokens: &[CssToken]) -> Vec<Declaration> {
    let mut decls = Vec::new();
    let mut current: Vec<CssToken> = Vec::new();
    /// A `;` separates declarations only outside parentheses: a `url(data:…;base64,…)`
    /// carries one, and cutting there leaves a source the engine cannot load.
    let mut depth = 0u32;
    let flush = |current: &mut Vec<CssToken>, decls: &mut Vec<Declaration>| {
        if let Some(d) = parse_one_declaration(current) {
            decls.push(d);
        }
        current.clear();
    };
    for t in tokens {
        match t {
            CssToken::Delim(';') if depth == 0 => flush(&mut current, &mut decls),
            CssToken::Delim('(') => {
                depth += 1;
                current.push(t.clone());
            }
            CssToken::Delim(')') => {
                depth = depth.saturating_sub(1);
                current.push(t.clone());
            }
            _ => current.push(t.clone()),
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
