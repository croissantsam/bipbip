//! Cascade and computed styles.
//!
//! For each element, collect matching declarations from all rules, order by
//! specificity then source order, and apply the winner per property. A small
//! set of inherited properties is propagated from the parent.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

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

/// Property map type: same API as `HashMap`, much cheaper to hash.
pub type PropMap = HashMap<String, Value, BuildHasherDefault<FxHasher>>;

use swiftforge_dom::{Document, NodeId, NodeKind};

use crate::selector::Selector;
use crate::stylesheet::{
    ContainerQuery, ContainerSize, Declaration, MediaContext, Stylesheet,
};
use crate::ua_defaults::apply_tag_defaults;
use std::cell::Cell;

thread_local! {
    /// Current animation time (ms) for time-based @keyframes interpolation.
    pub static ANIM_MS: Cell<f32> = const { Cell::new(0.0) };
}

/// Set the animation clock (ms).
pub fn set_anim_time(ms: f32) { ANIM_MS.with(|c| c.set(ms)); }

thread_local! {
    /// Whether `style` attributes are applied at all. A document whose policy
    /// does not allow inline styles (`style-src` without `'unsafe-inline'`)
    /// still carries the attribute; it just has no effect.
    static INLINE_STYLES: Cell<bool> = const { Cell::new(true) };
}

/// Allow or suppress author `style` attributes (`style-src`).
pub fn set_inline_styles(enabled: bool) { INLINE_STYLES.with(|c| c.set(enabled)); }

fn inline_styles() -> bool { INLINE_STYLES.with(|c| c.get()) }
use crate::value::Value;

/// Properties that inherit from the parent by default.
const INHERITED: &[&str] = &[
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
        if name.starts_with("--") {
            std::rc::Rc::make_mut(&mut self.custom).insert(name.to_string(), value);
        } else {
            self.props.insert(name.to_string(), value);
        }
    }

    /// Take the parent's custom properties. Shared, not copied: a node that
    /// declares none keeps the parent's map by reference.
    fn inherit_custom(&mut self, parent: &ComputedStyle) {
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
    fn resolve_vars(&mut self) {
        let keys: Vec<String> = self.props.keys().cloned().collect();
        for key in keys {
            if key.starts_with("--") {
                continue; // custom properties keep their raw value
            }
            let Some(val) = self.props.get(&key).cloned() else { continue };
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
                    self.props.remove(&key);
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
    cascade_with_media(doc, sheet, &MediaContext::screen(viewport_width, 800.0))
}

/// Compute styles against a full device context: the viewport size, the medium
/// (screen/print) and the two user preferences media queries can ask about.
///
/// No container is measured here, so a rule inside `@container` stays out: a
/// container query answered against the viewport would be a fake. The layout
/// stage calls [`cascade_with_container`] once it knows the container sizes.
pub fn cascade_with_media(
    doc: &Document,
    sheet: &Stylesheet,
    media: &MediaContext,
) -> HashMap<NodeId, ComputedStyle> {
    cascade_with_container(doc, sheet, media, &HashMap::new())
}

/// Compute styles with the container sizes the layout stage measured.
///
/// `containers` maps a container element to the size of its own content box. A
/// rule inside `@container` applies only when the subject's nearest such
/// ancestor — the one the query names, if it names one — satisfies every
/// enclosing query. An element with no entry is not a container, so the walk
/// keeps going up; with no container found the rule does not apply.
pub fn cascade_with_container(
    doc: &Document,
    sheet: &Stylesheet,
    media: &MediaContext,
    containers: &HashMap<NodeId, ContainerSize>,
) -> HashMap<NodeId, ComputedStyle> {
    let mut out: HashMap<NodeId, ComputedStyle> = HashMap::new();
    // M8 optimization: index rule indices by the subject compound's tag.
    // A rule whose subject requires a specific tag can only match that tag;
    // rules with no tag requirement go in the wildcard bucket. This avoids
    // testing every rule against every element while preserving results.
    let index = RuleIndex::build(sheet);
    // The two halves of the walk are timed only when a caller asked for the
    // split; see `timing.rs`. One flag read per cascade, no clock otherwise.
    let timing = crate::timing::enabled();
    crate::timing::reset();
    compute_subtree(
        doc, doc.root(), sheet, None, &mut out, media, &index, containers, timing,
    );
    crate::timing::finish();
    out
}



/// Rule index: candidate rule indices by the subject compound's most selective
/// key (id, then first class, then tag), plus a wildcard bucket. A rule is only
/// visited for elements that can possibly match it, which keeps Tailwind-sized
/// stylesheets (thousands of utility rules) off the per-element hot path.
pub(crate) struct RuleIndex {
    by_id: std::collections::HashMap<String, Vec<usize>>,
    by_class: std::collections::HashMap<String, Vec<usize>>,
    by_tag: std::collections::HashMap<String, Vec<usize>>,
    wildcard: Vec<usize>,
}

impl RuleIndex {
    pub(crate) fn build(sheet: &Stylesheet) -> Self {
        let mut by_id: std::collections::HashMap<String, Vec<usize>> = Default::default();
        let mut by_class: std::collections::HashMap<String, Vec<usize>> = Default::default();
        let mut by_tag: std::collections::HashMap<String, Vec<usize>> = Default::default();
        let mut wildcard = Vec::new();
        for (i, rule) in sheet.rules.iter().enumerate() {
            let first = rule.selectors.first().and_then(|s| s.compounds.last());
            let placed = match first {
                Some(c) if c.id.is_some() => {
                    by_id.entry(c.id.clone().unwrap()).or_default().push(i);
                    true
                }
                Some(c) if !c.classes.is_empty() => {
                    by_class.entry(c.classes[0].clone()).or_default().push(i);
                    true
                }
                Some(c) if c.tag.is_some() => {
                    by_tag.entry(c.tag.clone().unwrap()).or_default().push(i);
                    true
                }
                _ => false,
            };
            // A rule with several selectors may match through any of them, so it
            // is also reachable from the wildcard bucket.
            if !placed || rule.selectors.len() > 1 {
                wildcard.push(i);
            }
        }
        RuleIndex { by_id, by_class, by_tag, wildcard }
    }

    /// Candidate rule indices for an element.
    fn candidates<'a>(
        &'a self,
        tag: Option<&str>,
        id: Option<&str>,
        classes: &'a [&'a str],
    ) -> impl Iterator<Item = usize> + 'a {
        let by_id = id.and_then(|i| self.by_id.get(i)).into_iter().flatten();
        let by_tag = tag.and_then(|t| self.by_tag.get(t)).into_iter().flatten();
        let by_class = classes
            .iter()
            .filter_map(move |c| self.by_class.get(*c))
            .flatten();
        self.wildcard
            .iter()
            .chain(by_id)
            .chain(by_tag)
            .chain(by_class)
            .copied()
    }
}

/// Compute one element's style, without touching its children. Split from the
/// walk so a caller can style a tree in its own order, or not at all.
pub(crate) fn compute_one(
    doc: &Document,
    id: NodeId,
    sheet: &Stylesheet,
    parent: Option<&ComputedStyle>,
    media: &MediaContext,
    index: &RuleIndex,
    containers: &HashMap<NodeId, ContainerSize>,
    timing: bool,
) -> ComputedStyle {
    // Three setup segments, each timed only when the split was asked for.
    let tag_clock = timing.then(std::time::Instant::now);
    let mut style = ComputedStyle::default();

    // The user agent's presentation comes first: an author rule overrides it,
    // and an inherited value fills whatever it leaves unset. The heading sizes
    // must land here, before inheritance, or `font-size` is already inherited
    // from the body and every heading renders at body size.
    apply_tag_defaults(doc, id, &mut style);

    let tag_ns = tag_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);
    let inherit_clock = timing.then(std::time::Instant::now);
    // Start from inherited properties. Only a property nobody set yet inherits:
    // overwriting would replace the user agent's heading size with the body's.
    if let Some(p) = parent {
        for prop in INHERITED {
            if style.get(prop).is_none() {
                if let Some(v) = p.get(prop) {
                    style.set(prop, v.clone());
                }
            }
        }
    }

    let inherit_ns = inherit_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);
    let custom_clock = timing.then(std::time::Instant::now);
    // Custom properties (--*) inherit too: the map is shared with the parent, not
    // copied. A registered property with `inherits: false` must not reach the
    // child, so a sheet that registers any pays a removal here. Most sheets
    // register none, and then this costs one comparison per element.
    if let Some(p) = parent {
        style.inherit_custom(p);
        if !sheet.properties.is_empty() {
            for (name, reg) in sheet.properties.iter() {
                if !reg.inherits && style.custom.contains_key(name) {
                    std::rc::Rc::make_mut(&mut style.custom).remove(name);
                }
            }
        }
    }

    // A registered property nothing set takes its `initial-value`. This is the
    // lowest priority there is, so it runs before the author rules: any
    // declaration or inheritance above already filled the property.
    for (name, reg) in sheet.properties.iter() {
        if style.get(name).is_some() {
            continue;
        }
        if let Some(initial) = &reg.initial_value {
            let value = crate::value::parse_value(initial)
                .unwrap_or_else(|| Value::Raw(initial.clone()));
            style.set(name, value);
        }
    }

    let custom_ns = custom_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);
    // Match rules into an ordered list of (rule, specificity, pseudo), then
    // apply their declarations twice: normal first, `!important` after, so
    // important declarations win regardless of specificity. This replaces a
    // per-declaration String allocation and a per-element sort.
    //
    // Clock reads per element, only when the split was asked for: a normal
    // frame reads one flag and takes no clock read at all.
    let match_started = timing.then(std::time::Instant::now);
    let mut matched: Vec<(usize, (u32, u32, u32), u8)> = Vec::new();
    let subject_tag = doc.node(id).tag();
    let subject_id = doc.node(id).attributes().get("id");
    let class_attr = doc.node(id).attributes().get("class").unwrap_or("");
    let subject_classes: Vec<&str> = class_attr.split_ascii_whitespace().collect();
    let mut candidate_rules = 0u64;
    let mut selector_tests = 0u64;
    for rule_idx in index.candidates(subject_tag, subject_id, &subject_classes) {
        candidate_rules += 1;
        let rule = &sheet.rules[rule_idx];
        if let Some(queries) = &rule.media {
            // Every enclosing @media must match; inside one query, every
            // feature it names must hold.
            if !queries.iter().all(|q| q.matches_media(media)) {
                continue;
            }
        }
        // A `@container` rule needs the subject's nearest container, which only
        // the layout stage can measure; `@scope` needs a matching ancestor.
        if let Some(queries) = &rule.container {
            if !queries
                .iter()
                .all(|q| container_query_holds(doc, id, q, containers))
            {
                continue;
            }
        }
        if let Some(roots) = &rule.scope {
            if !has_scope_ancestor(doc, id, roots) {
                continue;
            }
        }
        for selector in &rule.selectors {
            selector_tests += 1;
            if selector.matches(doc, id) {
                // The pseudo-element the subject compound names, if any. A rule
                // for one of them styles that box, so its declarations are stored
                // under a per-pseudo key and never touch the element's own value.
                let pseudo = selector
                    .compounds
                    .last()
                    .and_then(|c| c.pseudos.iter().find_map(|p| match p.as_str() {
                        "before" => Some(1u8),
                        "after" => Some(2u8),
                        "marker" => Some(3u8),
                        "placeholder" => Some(4u8),
                        "first-line" => Some(5u8),
                        "first-letter" => Some(6u8),
                        "selection" => Some(7u8),
                        _ => None,
                    }))
                    .unwrap_or(0);
                matched.push((rule_idx, selector.specificity(), pseudo));
                break; // one matching selector per rule is enough
            }
        }
    }
    let match_ns = match_started.map_or(0, |t| t.elapsed().as_nanos() as u64);
    let apply_started = timing.then(std::time::Instant::now);
    // Normal declarations: an unlayered rule (`layer == u32::MAX`) beats every
    // layer, a later layer beats an earlier one, then specificity and source
    // order decide inside what is left.
    matched.sort_by(|a, b| {
        sheet.rules[a.0]
            .layer
            .cmp(&sheet.rules[b.0].layer)
            .then(a.1.cmp(&b.1))
            .then(a.0.cmp(&b.0))
    });
    // `!important` reverses the layer order: an important declaration in an
    // earlier layer beats one in a later layer, and every layered important
    // beats an unlayered one. Specificity and source order still apply inside a
    // layer, so this is a separate ordering over the same matches.
    let mut important_order = matched.clone();
    important_order.sort_by(|a, b| {
        sheet.rules[b.0]
            .layer
            .cmp(&sheet.rules[a.0].layer)
            .then(a.1.cmp(&b.1))
            .then(a.0.cmp(&b.0))
    });
    for (order, important) in [(&matched, false), (&important_order, true)] {
        for &(rule_idx, _, pseudo) in order {
            for decl in &sheet.rules[rule_idx].declarations {
                if decl.important != important {
                    continue;
                }
                if pseudo == 0 {
                    apply_declaration(&mut style, parent, &decl.name, decl.value.clone());
                } else {
                    let prefix = match pseudo {
                        1 => "__before:",
                        2 => "__after:",
                        3 => "__marker:",
                        4 => "__placeholder:",
                        5 => "__first-line:",
                        6 => "__first-letter:",
                        _ => "__selection:",
                    };
                    let name = format!("{prefix}{}", decl.name);
                    apply_declaration(&mut style, parent, &name, decl.value.clone());
                }
            }
        }
    }

    // Inline `style` declarations are author-level and win over the sheet — when
    // the document's policy allows them at all.
    if inline_styles() {
        if let Some(inline) = doc.node(id).attributes().get("style") {
            for decl in crate::parser::parse_inline_style(inline) {
                apply_declaration(&mut style, parent, &decl.name, decl.value);
            }
        }
    }

    // Apply the final (100%/to) keyframe state for elements with animation-name.
    let anim_name = match style.get("animation-name") {
        Some(Value::Ident(s)) => Some(s.clone()),
        Some(Value::Raw(s)) => Some(s.clone()),
        _ => None,
    };
    if let Some(name) = anim_name {
        if let Some(frames) = sheet.keyframes.get(&name) {
            let dur = style.get("animation-duration").map(animation_time_ms).unwrap_or(0.0);
            let delay = style.get("animation-delay").map(animation_time_ms).unwrap_or(0.0);
            let t = ANIM_MS.with(|c| c.get()) - delay;
            let progress = if dur > 0.0 { (t / dur).fract().clamp(0.0, 1.0) * 100.0 } else { 100.0 };
            let mut sorted: Vec<(f32, Vec<Declaration>)> = frames.clone();
            sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            // find surrounding frames
            let mut lo = &sorted[0];
            let mut hi = &sorted[sorted.len()-1];
            for w in sorted.windows(2) {
                if w[0].0 <= progress && progress <= w[1].0 { lo = &w[0]; hi = &w[1]; break; }
            }
            let span = (hi.0 - lo.0).max(1.0);
            // `animation-timing-function` eases each keyframe segment, not the
            // whole animation: the fraction is eased inside the segment.
            let timing = match style.get("animation-timing-function") {
                Some(Value::Ident(s)) | Some(Value::Raw(s)) => Some(s.clone()),
                _ => None,
            };
            let linear = ((progress - lo.0) / span).clamp(0.0, 1.0);
            let f = ease(timing.as_deref(), linear);
            for d in &lo.1 {
                let v = if let Some(hd) = hi.1.iter().find(|x| x.name == d.name) {
                    interp_value(&d.value, &hd.value, f)
                } else { d.value.clone() };
                style.set(&d.name, v);
            }
        }
    }

    // Expand the `flex` shorthand (`flex: 1` -> 1 1 0%) for layout.
    expand_flex_shorthand(&mut style);

    // Resolve var() references against custom properties on this element.
    style.resolve_vars();

    // What text falls back to once neither the author nor the parent said
    // anything. It waits until here because `color` and `font-size` inherit.
    apply_text_fallback(&mut style);

    // A family an `@font-face` declared is not the one this engine can paint:
    // no web font is fetched yet, so a declared face is never loaded. Dropping
    // it here lets the next family in the list apply, which is what a browser
    // shows while the font is still missing.
    crate::fonts::drop_unloaded_font_family(&mut style, sheet);

    let apply_ns = apply_started.map_or(0, |t| t.elapsed().as_nanos() as u64);
    if timing {
        crate::timing::add(match_ns, apply_ns, tag_ns, inherit_ns, custom_ns);
        crate::timing::add_match(candidate_rules, selector_tests);
    }
    style
}

fn compute_subtree(
    doc: &Document,
    id: NodeId,
    sheet: &Stylesheet,
    parent: Option<&ComputedStyle>,
    out: &mut HashMap<NodeId, ComputedStyle>,
    media: &MediaContext,
    index: &RuleIndex,
    containers: &HashMap<NodeId, ContainerSize>,
    timing: bool,
) {
    let style = compute_one(doc, id, sheet, parent, media, index, containers, timing);
    for &child in doc.node(id).children() {
        if doc.node(child).kind() == NodeKind::Element {
            compute_subtree(
                doc, child, sheet, Some(&style), out, media, index, containers, timing,
            );
        }
    }
    // Move the style into the map: children already borrowed it, so no clone.
    out.insert(id, style);
}

/// The nearest ancestor the layout stage measured as a container, and that the
/// query names if it names one.
fn nearest_container<'a>(
    doc: &Document,
    id: NodeId,
    query: &ContainerQuery,
    containers: &'a HashMap<NodeId, ContainerSize>,
) -> Option<&'a ContainerSize> {
    let mut current = doc.node(id).parent();
    while let Some(node) = current {
        if let Some(size) = containers.get(&node) {
            let named = query
                .name
                .as_deref()
                .map_or(true, |name| size.is_named(name));
            if named {
                return Some(size);
            }
        }
        current = doc.node(node).parent();
    }
    None
}

/// Does the subject's nearest container satisfy the query? A query with no
/// container above the subject never holds.
fn container_query_holds(
    doc: &Document,
    id: NodeId,
    query: &ContainerQuery,
    containers: &HashMap<NodeId, ContainerSize>,
) -> bool {
    nearest_container(doc, id, query, containers).is_some_and(|size| query.matches(size.width))
}

/// Is one of the `@scope` roots a strict ancestor of `id`?
///
/// The root itself is not in scope: the spec's implicit `:where(:scope)` prefix
/// carries a descendant combinator.
fn has_scope_ancestor(doc: &Document, id: NodeId, roots: &[Selector]) -> bool {
    let mut current = doc.node(id).parent();
    while let Some(node) = current {
        if roots.iter().any(|root| root.matches(doc, node)) {
            return true;
        }
        current = doc.node(node).parent();
    }
    false
}

/// Apply one declaration, resolving the CSS-wide keywords. `inherit` (and
/// `unset` on an inherited property) takes the parent's computed value instead
/// of being read as a literal keyword value — preflight's `a { color: inherit }`
/// otherwise left every link black instead of the surrounding text color.
fn apply_declaration(
    style: &mut ComputedStyle,
    parent: Option<&ComputedStyle>,
    name: &str,
    value: Value,
) {
    let keyword = match &value {
        Value::Ident(s) | Value::Raw(s) => s.trim().to_ascii_lowercase(),
        _ => String::new(),
    };
    let inherits = INHERITED.iter().any(|p| *p == name);
    let take_parent = |style: &mut ComputedStyle| match parent.and_then(|p| p.get(name).cloned()) {
        Some(v) => style.set(name, v),
        None => style.set(name, Value::Ident("unset".to_string())),
    };
    match keyword.as_str() {
        "inherit" => take_parent(style),
        "unset" | "revert" | "revert-layer" if inherits => take_parent(style),
        "initial" | "unset" | "revert" | "revert-layer" => {
            style.set(name, Value::Ident("unset".to_string()));
        }
        _ => {
            // `padding`/`margin` shorthands set four sides; expanding them here,
            // as the declaration is applied, keeps source order right: a later
            // longhand still overrides the side it names.
            if matches!(name, "padding" | "margin") {
                expand_box_shorthand(style, name, &value);
            }
            style.set(name, value);
        }
    }
}

/// `padding: 10px 20px` (or three, or four values) sets all four longhands,
/// following the CSS side order: top, right, bottom, left.
fn expand_box_shorthand(style: &mut ComputedStyle, name: &str, value: &Value) {
    let text = value_to_css(value);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() || tokens.len() > 4 {
        return;
    }
    let mut sides = Vec::with_capacity(tokens.len());
    for token in tokens {
        match crate::value::parse_value(token) {
            Some(v) => sides.push(v),
            None => return,
        }
    }
    let (top, right, bottom, left) = match sides.as_slice() {
        [a] => (a.clone(), a.clone(), a.clone(), a.clone()),
        [a, b] => (a.clone(), b.clone(), a.clone(), b.clone()),
        [a, b, c] => (a.clone(), b.clone(), c.clone(), b.clone()),
        [a, b, c, d] => (a.clone(), b.clone(), c.clone(), d.clone()),
        _ => return,
    };
    style.set(&format!("{name}-top"), top);
    style.set(&format!("{name}-right"), right);
    style.set(&format!("{name}-bottom"), bottom);
    style.set(&format!("{name}-left"), left);
}

/// What text falls back to when neither the author nor the parent set it: black
/// at 16px. This runs after the rules and after inheritance, because `color`
/// and `font-size` inherit and an inherited value beats the fallback.
fn apply_text_fallback(style: &mut ComputedStyle) {
    if style.get("font-size").is_none() {
        style.set(
            "font-size",
            Value::Length(16.0, crate::value::LengthUnit::Px),
        );
    }
    if style.get("color").is_none() {
        style.set("color", Value::NamedColor(crate::value::NamedColor::Black));
    }
}

/// The margins an unstyled document gets from the user agent. They are the
/// vertical rhythm a page has before any author CSS: without them two
/// paragraphs sit flush against each other, and every block on the page moves.
/// A side the author set keeps the author's value. `em` is resolved in layout
/// against the element's own font size, so a heading's margin scales with it.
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
        let replacement = props
            .get(&format!("--{name}"))
            .map(value_to_css)
            .filter(|s| !invalid(s))
            .or_else(|| fallback.map(|f| f.trim().to_string()));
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

/// Expand the `flex` shorthand into the longhands the layout engine reads.
fn expand_flex_shorthand(style: &mut ComputedStyle) {
    let Some(v) = style.get("flex").cloned() else { return };
    let text = value_to_css(&v);
    let toks: Vec<&str> = text.split_whitespace().collect();
    let zero = Value::Length(0.0, crate::value::LengthUnit::Percent);
    let auto = Value::Ident("auto".to_string());
    let (grow, shrink, basis) = match toks.as_slice() {
        [] => return,
        ["none"] => (0.0, 0.0, auto),
        ["auto"] => (1.0, 1.0, auto),
        ["initial"] => (0.0, 1.0, auto),
        [a] => (a.parse().unwrap_or(0.0), 1.0, zero),
        [a, b] => (a.parse().unwrap_or(0.0), b.parse().unwrap_or(1.0), zero),
        [a, b, c] => (
            a.parse().unwrap_or(0.0),
            b.parse().unwrap_or(1.0),
            crate::value::parse_value(c).unwrap_or(auto),
        ),
        _ => return,
    };
    if style.get("flex-grow").is_none() {
        style.set("flex-grow", Value::Number(grow));
    }
    if style.get("flex-shrink").is_none() {
        style.set("flex-shrink", Value::Number(shrink));
    }
    if style.get("flex-basis").is_none() {
        style.set("flex-basis", basis);
    }
}

/// An animation time in milliseconds. A bare number is already milliseconds
/// (the engine's own unit); a CSS time (`1s`, `250ms`) converts.
fn animation_time_ms(value: &Value) -> f32 {
    let text = match value {
        Value::Number(n) => return *n,
        Value::Length(n, _) => return *n,
        Value::Raw(s) | Value::Ident(s) => s.trim().to_ascii_lowercase(),
        _ => return 0.0,
    };
    if let Some(n) = text.strip_suffix("ms") {
        return n.trim().parse().unwrap_or(0.0);
    }
    if let Some(n) = text.strip_suffix('s') {
        return n.trim().parse::<f32>().map(|v| v * 1000.0).unwrap_or(0.0);
    }
    text.parse().unwrap_or(0.0)
}

/// Apply an `animation-timing-function` to a 0..1 fraction.
///
/// `linear` and an absent function are the identity; the named curves are the
/// CSS cubic-béziers, and `steps(n, start|end)` quantizes the fraction to `n`
/// steps. An unknown or malformed function falls back to linear.
fn ease(name: Option<&str>, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let Some(raw) = name else { return t };
    let name = raw.trim().to_ascii_lowercase();
    match name.as_str() {
        "linear" | "" => t,
        "ease" => cubic_bezier(0.25, 0.1, 0.25, 1.0, t),
        "ease-in" => cubic_bezier(0.42, 0.0, 1.0, 1.0, t),
        "ease-out" => cubic_bezier(0.0, 0.0, 0.58, 1.0, t),
        "ease-in-out" => cubic_bezier(0.42, 0.0, 0.58, 1.0, t),
        // `steps(1, start)` jumps at the beginning, `steps(1, end)` at the end.
        "step-start" => if t > 0.0 { 1.0 } else { 0.0 },
        "step-end" => if t >= 1.0 { 1.0 } else { 0.0 },
        other => {
            if let Some(inner) = other
                .strip_prefix("steps(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let parts: Vec<&str> = inner.split(',').collect();
                let count: f32 = parts
                    .first()
                    .and_then(|n| n.trim().parse::<f32>().ok())
                    .unwrap_or(1.0)
                    .max(1.0);
                let start = parts
                    .get(1)
                    .map(|p| p.trim().eq_ignore_ascii_case("start"))
                    .unwrap_or(false);
                // A step landing exactly on the boundary belongs to the step
                // that starts there in `steps(n, start)`.
                let scaled = t * count;
                let mut k = if start {
                    (scaled + 1e-6).ceil()
                } else {
                    scaled.floor()
                };
                k = k.clamp(0.0, count);
                return if t >= 1.0 { 1.0 } else { k / count };
            }
            if let Some(inner) = other
                .strip_prefix("cubic-bezier(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let nums: Vec<f32> = inner
                    .split(',')
                    .filter_map(|n| n.trim().parse().ok())
                    .collect();
                if nums.len() == 4 {
                    return cubic_bezier(nums[0], nums[1], nums[2], nums[3], t);
                }
            }
            t
        }
    }
}

/// The y of a CSS `cubic-bezier(x1, y1, x2, y2)` curve at `x`, solved for the
/// curve's parameter by bisection (30 halvings are far below a pixel).
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let clamp_unit = |v: f32| v.clamp(0.0, 1.0);
    let (x1, y1, x2, y2) = (clamp_unit(x1), y1, clamp_unit(x2), y2);
    let bezier = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if bezier(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier(y1, y2, (lo + hi) / 2.0)
}

/// Linearly interpolate two numeric/color values.
fn interp_value(a: &Value, b: &Value, f: f32) -> Value {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => Value::Number(x + (y - x) * f),
        _ => {
            let ca = a.to_rgb();
            let cb = b.to_rgb();
            if let (Some((r1,g1,b1)), Some((r2,g2,b2))) = (ca, cb) {
                let r = (r1 as f32 + (r2 as f32 - r1 as f32)*f) as u8;
                let g = (g1 as f32 + (g2 as f32 - g1 as f32)*f) as u8;
                let bl = (b1 as f32 + (b2 as f32 - b1 as f32)*f) as u8;
                return Value::Color(r,g,bl);
            }
            if f >= 1.0 { b.clone() } else { a.clone() }
        }
    }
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
        let styles = cascade(&doc, &sheet);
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
