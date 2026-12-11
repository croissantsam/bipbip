//! The at-rules a stylesheet can carry.
//!
//! `parser.rs` keeps the ordinary rule loop and calls [`parse_at_rule`] when it
//! meets an `@`. Each at-rule gets one small function here: the block it reads,
//! the nesting it adds and the rule it hands back to the loop.

use crate::tokenizer::CssToken;

use super::conditions::parse_media_query;
use super::{
    parse_block_body, parse_container_query, parse_keyframes, parse_registered_property,
    parse_rules, parse_scope_root, parse_selector_list, push_token_text, skip_block,
    take_block_body, Nest, Sink,
};

/// Read and handle one at-rule, with `i` on its `@`. Its prelude, its block and
/// the closing brace are all consumed.
pub(super) fn parse_at_rule(tokens: &[CssToken], i: &mut usize, nest: &Nest, out: &mut Sink<'_>) {
    // Read the at-rule prelude up to its block or, for a statement at-rule
    // (`@layer a, b;`, `@import …`), up to the semicolon.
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
    // A statement at-rule has no block. `@layer a, b;` fixes the order of the
    // layers named there; everything else (`@import`, `@charset`,
    // `@namespace`) has no effect on this engine.
    if *i < tokens.len() && tokens[*i] == CssToken::Delim(';') {
        *i += 1;
        statement_at_rule(prelude.trim(), out);
        return;
    }
    if *i >= tokens.len() || tokens[*i] != CssToken::Delim('{') {
        return;
    }
    *i += 1; // consume '{'
    let trimmed = prelude.trim();
    let pl = trimmed.to_ascii_lowercase();
    if pl.starts_with("media") {
        media_block(tokens, i, trimmed, nest, out);
    } else if pl.starts_with("keyframes") || pl.starts_with("-webkit-keyframes") {
        let name = trimmed
            .splitn(2, char::is_whitespace)
            .nth(1)
            .unwrap_or("")
            .trim()
            .to_string();
        parse_keyframes(tokens, i, name, out.keyframes);
    } else if pl.starts_with("layer") {
        layer_block(tokens, i, trimmed, nest, out);
    } else if pl.starts_with("supports") {
        supports_block(tokens, i, trimmed, nest, out);
    } else if pl.starts_with("container") {
        container_block(tokens, i, trimmed, nest, out);
    } else if pl.starts_with("property") {
        property_block(tokens, i, trimmed, out);
    } else if pl.starts_with("scope") {
        scope_block(tokens, i, trimmed, nest, out);
    } else if pl.starts_with("starting-style") {
        // `@starting-style` gives a freshly inserted element the style an entry
        // transition starts from. The engine runs no transitions on insertion,
        // so the block is read and has no effect: applying it as the resting
        // style would be a fake.
        skip_block(tokens, i);
    } else if pl.starts_with("theme") {
        theme_block(tokens, i, nest, out);
    } else {
        // Unsupported at-rule: skip its block.
        skip_block(tokens, i);
    }
    if *i < tokens.len() && tokens[*i] == CssToken::Delim('}') {
        *i += 1;
    }
}

/// A statement at-rule: `@layer a, b;` fixes the order of the layers it names.
fn statement_at_rule(prelude: &str, out: &mut Sink<'_>) {
    if prelude.len() >= 5 && prelude[..5].eq_ignore_ascii_case("layer") {
        for name in prelude[5..].split(',') {
            let name = name.trim();
            if !name.is_empty() {
                out.layers.named(name);
            }
        }
    }
}

/// `@media … { … }`. Nested queries accumulate: every enclosing `@media` must
/// match.
fn media_block(tokens: &[CssToken], i: &mut usize, prelude: &str, nest: &Nest, out: &mut Sink<'_>) {
    let mut inner = nest.clone();
    let mut queries = nest.media.clone().unwrap_or_default();
    queries.push(parse_media_query(prelude));
    inner.media = Some(queries);
    parse_rules(tokens, i, &inner, out);
}

/// `@layer name { … }`. A reopened layer keeps its first index; an anonymous
/// layer takes a fresh one.
fn layer_block(tokens: &[CssToken], i: &mut usize, prelude: &str, nest: &Nest, out: &mut Sink<'_>) {
    let name = prelude.get(5..).unwrap_or("").trim();
    let idx = if name.is_empty() {
        out.layers.anonymous()
    } else {
        out.layers.named(name)
    };
    let mut inner = out.with_layer(idx);
    parse_rules(tokens, i, nest, &mut inner);
}

/// `@supports … { … }`. Ask the engine what it implements instead of assuming
/// yes.
fn supports_block(tokens: &[CssToken], i: &mut usize, prelude: &str, nest: &Nest, out: &mut Sink<'_>) {
    let condition = prelude.get(8..).unwrap_or("");
    if crate::supports::evaluate(condition) {
        parse_rules(tokens, i, nest, out);
    } else {
        skip_block(tokens, i);
    }
}

/// `@container … { … }`. A container query asks about the container's own
/// width, so the block is kept with its condition and the cascade applies it
/// only when the layout stage reports a matching container. A condition this
/// engine cannot read skips the block.
fn container_block(tokens: &[CssToken], i: &mut usize, prelude: &str, nest: &Nest, out: &mut Sink<'_>) {
    match parse_container_query(prelude.get(9..).unwrap_or("")) {
        Some(query) => {
            let mut inner = nest.clone();
            inner.container.get_or_insert_with(Vec::new).push(query);
            parse_rules(tokens, i, &inner, out);
        }
        None => skip_block(tokens, i),
    }
}

/// `@property --brand { … }`. The descriptors are read here; the cascade honours
/// `inherits` and `initial-value` (`syntax` is parsed, not enforced).
fn property_block(tokens: &[CssToken], i: &mut usize, prelude: &str, out: &mut Sink<'_>) {
    let name = prelude.get(8..).unwrap_or("").trim().to_string();
    let body = take_block_body(tokens, i);
    if name.starts_with("--") {
        out.properties.insert(name, parse_registered_property(&body));
    }
}

/// `@scope (.card) { … }`. The inner rules apply only under the scope root. A
/// nested `@scope`, or a `to (…)` limit, needs a boundary this engine does not
/// implement: the block is skipped rather than applied past its limit.
fn scope_block(tokens: &[CssToken], i: &mut usize, prelude: &str, nest: &Nest, out: &mut Sink<'_>) {
    match parse_scope_root(prelude.get(5..).unwrap_or("")) {
        Some(roots) if nest.scope.is_none() => {
            let mut inner = nest.clone();
            inner.scope = Some(roots);
            parse_rules(tokens, i, &inner, out);
        }
        _ => skip_block(tokens, i),
    }
}

/// Tailwind v4 `@theme`: design tokens are custom properties that apply to
/// `:root`. The body is parsed as a `:root` rule so `var(--token)` references
/// resolve.
fn theme_block(tokens: &[CssToken], i: &mut usize, nest: &Nest, out: &mut Sink<'_>) {
    let body_tokens = take_block_body(tokens, i);
    let selectors = parse_selector_list(":root");
    parse_block_body(&body_tokens, &selectors, nest, out);
}
