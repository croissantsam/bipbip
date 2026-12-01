//! Cascade and computed styles.
//!
//! For each element, collect matching declarations from all rules, order by
//! specificity then source order, and apply the winner per property. A small
//! set of inherited properties is propagated from the parent.

use std::collections::HashMap;

use swiftforge_dom::{Document, NodeId, NodeKind};

use crate::stylesheet::Stylesheet;
use crate::value::Value;

/// Properties that inherit from the parent by default.
const INHERITED: &[&str] = &[
    "color",
    "font-size",
    "font-family",
    "font-weight",
    "text-align",
];

/// Computed style for one element: a property map.
#[derive(Debug, Clone, Default)]
pub struct ComputedStyle {
    props: HashMap<String, Value>,
}

impl ComputedStyle {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.props.get(name)
    }

    pub fn get_ident(&self, name: &str) -> Option<&str> {
        match self.props.get(name) {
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
        self.props.insert(name.to_string(), value);
    }

    /// Resolve any `var(--name, fallback)` values against custom properties
    /// defined on this element. Unresolvable references without a fallback
    /// leave the property unset (invalid at computed-value time).
    fn resolve_vars(&mut self) {
        let keys: Vec<String> = self.props.keys().cloned().collect();
        for key in keys {
            if key.starts_with("--") {
                continue; // custom properties keep their raw value
            }
            let val = self.props.get(&key).cloned().unwrap();
            if let Value::Var(name, fallback) = val {
                let resolved = self
                    .props
                    .get(&format!("--{name}"))
                    .cloned()
                    .map(|v| match v {
                        Value::Raw(ref r) => {
                            crate::value::parse_value(r).unwrap_or(v.clone())
                        }
                        other => other,
                    })
                    .or(fallback.map(|b| *b));
                match resolved {
                    Some(v) => {
                        self.props.insert(key, v);
                    }
                    None => {
                        self.props.remove(&key);
                    }
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.props.is_empty()
    }
}

/// Compute styles for every element in the document, returning a map keyed by
/// [`NodeId`]. Traversal is pre-order so parents are computed before children.
pub fn cascade(doc: &Document, sheet: &Stylesheet) -> HashMap<NodeId, ComputedStyle> {
    cascade_with_viewport(doc, sheet, 1280.0)
}

/// Compute styles, evaluating media queries against `viewport_width`.
pub fn cascade_with_viewport(
    doc: &Document,
    sheet: &Stylesheet,
    viewport_width: f32,
) -> HashMap<NodeId, ComputedStyle> {
    let mut out: HashMap<NodeId, ComputedStyle> = HashMap::new();
    // Precompute each rule's specificity once.
    let rule_order: Vec<(usize, (u32, u32, u32))> = sheet
        .rules
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let spec = r
                .selectors
                .iter()
                .map(|s| s.specificity())
                .max()
                .unwrap_or((0, 0, 0));
            (i, spec)
        })
        .collect();

    // M8 optimization: index rule indices by the subject compound's tag.
    // A rule whose subject requires a specific tag can only match that tag;
    // rules with no tag requirement go in the wildcard bucket. This avoids
    // testing every rule against every element while preserving results.
    let index = RuleIndex::build(sheet);

    compute_subtree(doc, doc.root(), sheet, &rule_order, None, &mut out, viewport_width, &index);
    out
}

/// Rule index: subject-tag -> candidate rule indices (plus wildcard bucket).
struct RuleIndex {
    by_tag: std::collections::HashMap<String, Vec<usize>>,
    wildcard: Vec<usize>,
}

impl RuleIndex {
    fn build(sheet: &Stylesheet) -> Self {
        let mut by_tag: std::collections::HashMap<String, Vec<usize>> = Default::default();
        let mut wildcard = Vec::new();
        for (i, rule) in sheet.rules.iter().enumerate() {
            // Use the most specific selector's subject tag as the bucket key.
            let mut placed = false;
            for sel in &rule.selectors {
                if let Some(subject) = sel.compounds.last() {
                    if let Some(tag) = &subject.tag {
                        by_tag.entry(tag.clone()).or_default().push(i);
                        placed = true;
                        break;
                    }
                }
            }
            if !placed {
                wildcard.push(i);
            }
        }
        RuleIndex { by_tag, wildcard }
    }

    /// Candidate rule indices that could match an element with `tag`.
    fn candidates<'a>(&'a self, tag: Option<&str>) -> impl Iterator<Item = usize> + 'a {
        let tag = tag.unwrap_or("");
        self.wildcard
            .iter()
            .chain(self.by_tag.get(tag).into_iter().flatten())
            .copied()
    }
}

fn compute_subtree(
    doc: &Document,
    id: NodeId,
    sheet: &Stylesheet,
    rule_order: &[(usize, (u32, u32, u32))],
    parent: Option<&ComputedStyle>,
    out: &mut HashMap<NodeId, ComputedStyle>,
    viewport_width: f32,
    index: &RuleIndex,
) {
    let mut style = ComputedStyle::default();

    // Start from inherited properties.
    if let Some(p) = parent {
        for prop in INHERITED {
            if let Some(v) = p.get(prop) {
                style.set(prop, v.clone());
            }
        }
        // Custom properties (--*) inherit too.
        for (k, v) in p.props.iter() {
            if k.starts_with("--") {
                style.set(k, v.clone());
            }
        }
    }

    // Apply matching declarations in cascade order (specificity, then source).
    let mut winners: Vec<(usize, (u32, u32, u32), bool, String, Value)> = Vec::new();
    let subject_tag = doc.node(id).tag();
    for rule_idx in index.candidates(subject_tag) {
        let rule = &sheet.rules[rule_idx];
        if let Some(mq) = &rule.media {
            if !mq.matches(viewport_width) {
                continue;
            }
        }
        for selector in &rule.selectors {
            if selector.matches(doc, id) {
                let spec = selector.specificity();
                // Detect ::before / ::after on the subject compound.
                let pseudo = selector.compounds.last()
                    .and_then(|c| c.pseudos.iter().find(|p| *p=="before" || *p=="after"));
                let prefix = match pseudo.map(|s| s.as_str()) {
                    Some("before") => "__before:",
                    Some("after") => "__after:",
                    _ => "",
                };
                for decl in &rule.declarations {
                    winners.push((rule_idx, spec, decl.important, format!("{prefix}{}", decl.name), decl.value.clone()));
                }
                break; // one matching selector per rule is enough
            }
        }
    }
    // Cascade order: !important first, then specificity, then source order (later wins).
    winners.sort_by(|a, b| {
        sheet.rules[a.0].layer.cmp(&sheet.rules[b.0].layer) // later layer wins
            .then(a.2.cmp(&b.2)) // important (true) sorts last -> wins
            .then(a.1.cmp(&b.1))
            .then(a.0.cmp(&b.0))
    });
    for (_, _, _, name, value) in winners {
        style.set(&name, value);
    }

    // Apply the final (100%/to) keyframe state for elements with animation-name.
    let anim_name = match style.get("animation-name") {
        Some(Value::Ident(s)) => Some(s.clone()),
        Some(Value::Raw(s)) => Some(s.clone()),
        _ => None,
    };
    if let Some(name) = anim_name {
        if let Some(frames) = sheet.keyframes.get(&name) {
            if let Some((_, decls)) = frames.iter().max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)) {
                for d in decls {
                    style.set(&d.name, d.value.clone());
                }
            }
        }
    }

    // Resolve var() references against custom properties on this element.
    style.resolve_vars();

    // Tag-based presentational defaults (only if not set by CSS).
    apply_tag_defaults(doc, id, &mut style);

    out.insert(id, style.clone());

    for &child in doc.node(id).children() {
        if doc.node(child).kind() == NodeKind::Element {
            compute_subtree(doc, child, sheet, rule_order, Some(&style), out, viewport_width, index);
        }
    }
}

fn apply_tag_defaults(doc: &Document, id: NodeId, style: &mut ComputedStyle) {
    let tag = match doc.node(id).tag() {
        Some(t) => t,
        None => return,
    };
    let default_display = match tag {
        "html" | "body" | "div" | "p" | "section" | "article" | "header" | "footer" | "nav"
        | "main" | "aside" | "ul" | "ol" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
        | "blockquote" | "pre" | "table" | "form" | "fieldset" | "figure" | "figcaption" => "block",
        "span" | "a" | "em" | "strong" | "b" | "i" => "inline",
        _ => "inline",
    };
    if style.get("display").is_none() {
        style.set("display", Value::Ident(default_display.to_string()));
    }
    let default_font = match tag {
        "h1" => 32.0,
        "h2" => 24.0,
        "h3" => 18.72,
        "h4" => 16.0,
        "h5" => 13.28,
        "h6" => 10.72,
        _ => 16.0,
    };
    if style.get("font-size").is_none() {
        style.set(
            "font-size",
            Value::Length(default_font, crate::value::LengthUnit::Px),
        );
    }
    if style.get("color").is_none() {
        style.set("color", Value::NamedColor(crate::value::NamedColor::Black));
    }
}