//! The computed style: one element's property map, the custom properties it
//! inherits, and the `var()` machinery that resolves them.
//!
//! `cascade.rs` decides which declaration wins and walks the tree; this
//! module holds the value that lands in and the rules for a value that
//! refers to another (`var(--name, fallback)`). Two responsibilities, two
//! files, so neither approaches the file limit in `AGENTS.md` rule 6.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::value::Value;

/// A small multiply-rotate hasher (as used by rustc). Property names are short
/// ASCII strings looked up many times per render; SipHash dominated the cascade.
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.hash = (self.hash.rotate_left(5) ^ *b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn finish(&self) -> u64 {
        self.hash
    }
}

/// Property map type: same API as `HashMap`, much cheaper to hash. Keys are
/// interned (`crate::intern`), so a restyle neither allocates nor frees a key
/// string: about 17 000 of them went through `free` per frame before.
pub type PropMap = HashMap<&'static str, Value, BuildHasherDefault<FxHasher>>;

/// Properties that inherit from the parent by default.
pub(crate) const INHERITED: &[&str] = &[
    "color",
    "font-size",
    "font-family",
    "font-weight",
    "font-style",
    "line-height",
    "text-align",
    "letter-spacing",
    "word-spacing",
    "visibility",
    "white-space",
    "text-transform",
];

/// Computed style for one element: an ordinary property map and the custom
/// properties (`--x`) inherited along its path.
///
/// The custom map is shared with the parent. A subtree that declares no custom
/// property therefore copies nothing — inheriting is a reference-count bump —
/// and the first declaration on a path copies the map once, on write. Copying
/// every custom property into every element was 3.3 ms of an 8 ms cascade on a
/// themed page (`docs/performance/frame-stages.md`, 2026-12-10).
#[derive(Debug, Clone, Default)]
pub struct ComputedStyle {
    props: PropMap,
    custom: std::rc::Rc<PropMap>,
}

impl ComputedStyle {
    pub fn get(&self, name: &str) -> Option<&Value> {
        if name.starts_with("--") {
            self.custom.get(name)
        } else {
            self.props.get(name)
        }
    }

    pub fn get_ident(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(Value::Ident(s)) => Some(s),
            _ => None,
        }
    }

    /// Display value, defaulting to a tag-based default.
    pub fn display(&self) -> &str {
        match self.props.get("display") {
            Some(Value::Ident(s)) => s,
            _ => "inline",
        }
    }

    pub fn set(&mut self, name: &str, value: Value) {
        let key = crate::intern::intern(name);
        if name.starts_with("--") {
            std::rc::Rc::make_mut(&mut self.custom).insert(key, value);
        } else {
            self.props.insert(key, value);
        }
    }

    /// Drop one custom property, copying the map only when a child shares it:
    /// a registered property with `inherits: false` must not reach the child.
    pub(crate) fn forget_custom(&mut self, name: &str) {
        std::rc::Rc::make_mut(&mut self.custom).remove(name);
    }

    /// Take the parent's custom properties. Shared, not copied: a node that
    /// declares none keeps the parent's map by reference.
    pub(crate) fn inherit_custom(&mut self, parent: &ComputedStyle) {
        self.custom = std::rc::Rc::clone(&parent.custom);
    }

    /// Remove a property, so whatever stands behind it applies: a tag default, an
    /// inherited value on the next cascade, or nothing at all.
    pub fn remove(&mut self, name: &str) {
        if name.starts_with("--") {
            std::rc::Rc::make_mut(&mut self.custom).remove(name);
        } else {
            self.props.remove(name);
        }
    }

    /// Resolve `var(--name, fallback)` references against custom properties on
    /// this element, including references nested inside other functions
    /// (e.g. `calc(var(--spacing) * 4)` and theme aliases like
    /// `--color-foreground: var(--foreground)`). Unresolvable references
    /// without a fallback leave the property unset (invalid at computed-value
    /// time), as CSS requires.
    pub(crate) fn resolve_vars(&mut self) {
        let keys: Vec<&'static str> = self.props.keys().copied().collect();
        for key in keys {
            if key.starts_with("--") {
                continue; // custom properties keep their raw value
            }
            let Some(val) = self.props.get(key).cloned() else { continue };
            // Most declarations are plain values; only format the few that can
            // reference a custom property (formatting every value on every
            // node dominated the cascade).
            let maybe_var = match &val {
                Value::Var(..) => true,
                Value::Raw(s) | Value::Ident(s) => s.contains("var("),
                _ => false,
            };
            if !maybe_var {
                continue;
            }
            let text = value_to_css(&val);
            let replaced = substitute_vars(&text, &self.custom, 0);
            match crate::value::parse_value(&replaced) {
                Some(Value::Var(..)) | None => {
                    self.props.remove(key);
                }
                Some(v) => {
                    self.props.insert(key, v);
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.props.is_empty() && self.custom.is_empty()
    }
}

/// Serialize a value back to CSS text (used for var() substitution).
pub(crate) fn value_to_css(v: &Value) -> String {
    match v {
        Value::Var(n, fb) => match fb {
            Some(f) => format!("var(--{n}, {})", value_to_css(f)),
            None => format!("var(--{n})"),
        },
        Value::Raw(s) | Value::Ident(s) => s.clone(),
        Value::Length(n, u) => format!("{n}{}", match u {
            crate::value::LengthUnit::Px => "px",
            crate::value::LengthUnit::Em => "em",
            crate::value::LengthUnit::Rem => "rem",
            crate::value::LengthUnit::Percent => "%",
        }),
        Value::Number(n) => n.to_string(),
        Value::Color(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Value::ColorA(r, g, b, a) => format!("rgba({r},{g},{b},{a})"),
        Value::NamedColor(c) => match c {
            crate::value::NamedColor::Black => "black",
            crate::value::NamedColor::White => "white",
            crate::value::NamedColor::Red => "red",
            crate::value::NamedColor::Green => "green",
            crate::value::NamedColor::Blue => "blue",
            crate::value::NamedColor::Gray => "gray",
            crate::value::NamedColor::Transparent => "transparent",
        }
        .to_string(),
    }
}

/// Split `var()` arguments at the first top-level comma.
fn split_top_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return (&s[..i], Some(&s[i + 1..])),
            _ => {}
        }
    }
    (s, None)
}

/// Replace every `var(--name, fallback)` in `text`, recursively resolving the
/// substituted custom-property values.
fn substitute_vars(text: &str, props: &PropMap, depth: u32) -> String {
    if depth > 16 {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(pos) = rest.find("var(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        let mut d = 1i32;
        let mut close = None;
        for (k, c) in after.char_indices() {
            match c {
                '(' => d += 1,
                ')' => {
                    d -= 1;
                    if d == 0 {
                        close = Some(k);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(k) = close else {
            out.push_str(&rest[pos..]);
            return out;
        };
        let (name, fallback) = split_top_comma(&after[..k]);
        let name = name.trim().trim_start_matches("--");
        // The CSS-wide keywords make a custom property invalid at
        // computed-value time, so the fallback applies instead.
        let invalid = |s: &str| {
            matches!(s.trim(), "initial" | "unset" | "inherit" | "revert" | "revert-layer")
        };
        // Most elements declare no custom property at all; the lookup key is a
        // fresh name, so it is built only when the map can answer.
        let found = if props.is_empty() {
            None
        } else {
            let key = crate::intern::intern(&format!("--{name}"));
            props.get(key).map(value_to_css).filter(|s| !invalid(s))
        };
        let replacement = found.or_else(|| fallback.map(|f| f.trim().to_string()));
        match replacement {
            Some(r) => out.push_str(&substitute_vars(&r, props, depth + 1)),
            // Unresolvable: keep the reference so resolve_vars drops the property.
            None => out.push_str(&rest[pos..pos + 4 + k + 1]),
        }
        rest = &after[k + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why: copying every custom property into every element cost 3.3 ms of an
    /// 8 ms cascade on a themed page. A child that declares none must share the
    /// parent's map by reference, and must still see the values.
    #[test]
    fn a_child_without_custom_properties_shares_the_parents_map() {
        let doc = swiftforge_html::parse("<div class='outer'><p>x</p></div>");
        let sheet = crate::parser::parse_stylesheet(
            ".outer { --brand: red; color: var(--brand) } p { color: var(--brand) }",
        );
        let styles = crate::cascade::cascade(&doc, &sheet);
        let outer = doc
            .descendants(doc.root())
            .into_iter()
            .find(|&i| doc.node(i).attributes().get("class") == Some("outer"))
            .expect("the .outer div");
        let child = doc
            .descendants(outer)
            .into_iter()
            .find(|&i| doc.node(i).tag() == Some("p"))
            .expect("the paragraph");
        let parent_style = styles.get(&outer).expect("the parent style");
        let child_style = styles.get(&child).expect("the child style");
        assert!(
            std::rc::Rc::ptr_eq(&parent_style.custom, &child_style.custom),
            "the child copied the custom-property map"
        );
        assert_eq!(child_style.get("--brand"), parent_style.get("--brand"));
    }
}
