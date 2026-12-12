//! Cascade and computed styles.
//!
//! For each element, collect matching declarations from all rules, order by
//! specificity then source order, and apply the winner per property. A small
//! set of inherited properties is propagated from the parent.

use std::collections::HashMap;

use swiftforge_dom::{Document, NodeId, NodeKind};

use crate::selector::Selector;
use crate::stylesheet::{
    ContainerQuery, ContainerSize, Declaration, MediaContext, Stylesheet,
};
use crate::rule_index::RuleIndex;
use crate::ua_defaults::apply_tag_defaults;
use crate::value::Value;
use std::cell::Cell;

pub use crate::computed::ComputedStyle;
use crate::computed::{value_to_css, INHERITED};

thread_local! {
    /// Current animation time (ms) for time-based @keyframes interpolation.
    pub static ANIM_MS: Cell<f32> = const { Cell::new(0.0) };
}

/// Set the animation clock (ms).
pub fn set_anim_time(ms: f32) { ANIM_MS.with(|c| c.set(ms)); }

/// The animation clock (ms) `@keyframes` and transitions read.
pub(crate) fn anim_time() -> f32 { ANIM_MS.with(|c| c.get()) }

thread_local! {
    /// Whether `style` attributes are applied at all. A document whose policy
    /// does not allow inline styles (`style-src` without `'unsafe-inline'`)
    /// still carries the attribute; it just has no effect.
    static INLINE_STYLES: Cell<bool> = const { Cell::new(true) };
}

/// Allow or suppress author `style` attributes (`style-src`).
pub fn set_inline_styles(enabled: bool) { INLINE_STYLES.with(|c| c.set(enabled)); }

fn inline_styles() -> bool { INLINE_STYLES.with(|c| c.get()) }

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
    // Everything the stage does is timed only when a caller asked for the
    // split; see `timing.rs`. One flag read per cascade, no clock otherwise.
    let timing = crate::timing::enabled();
    crate::timing::reset();
    // The index visits every rule of the sheet once, and it used to sit outside
    // every counter: on the Google fixture that was 76 557 rules the stage
    // reported time for and no part owned.
    let build_clock = timing.then(std::time::Instant::now);
    let index = RuleIndex::build(sheet);
    let build_ns = build_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);
    let walk_clock = timing.then(std::time::Instant::now);
    let request = StyleRequest {
        doc,
        sheet,
        media,
        index: &index,
        containers,
        timing,
    };
    // A transition belongs to one document: a new one starts with no past.
    crate::transition::begin(doc as *const Document as usize);
    request.compute_subtree(doc.root(), None, &mut out);
    // A node the walk did not reach (it left the tree) keeps no rows.
    crate::transition::prune(&out.keys().copied().collect::<Vec<_>>());
    let walk_ns = walk_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);
    crate::timing::set_extra(build_ns, walk_ns);
    crate::timing::finish();
    out
}
/// Everything one walk reads: the document, the sheet it applies, the device
/// context, the rule index and the container sizes the layout stage measured.
///
/// Bundled in one struct so the walk passes a single reference down instead of
/// eight arguments: five is the target in `docs/engineering/rust-guidelines.md`.
struct StyleRequest<'a> {
    doc: &'a Document,
    sheet: &'a Stylesheet,
    media: &'a MediaContext,
    index: &'a RuleIndex,
    containers: &'a HashMap<NodeId, ContainerSize>,
    timing: bool,
}

/// One element's matches: the rules that matched it, and the two counters the
/// timing report publishes (candidate rules and selector tests).
struct Matched {
    rules: Vec<(usize, (u32, u32, u32), u8)>,
    candidate_rules: u64,
    selector_tests: u64,
}

impl<'a> StyleRequest<'a> {
    /// Compute one element's style, without touching its children. Split from
    /// the walk so a caller can style a tree in its own order, or not at all.
    pub(crate) fn compute_one(&self, id: NodeId, parent: Option<&ComputedStyle>) -> ComputedStyle {
        let timing = self.timing;
        // Each segment below is timed only when the split was asked for.
        let tag_clock = timing.then(std::time::Instant::now);
        let mut style = ComputedStyle::default();

        // The user agent's presentation comes first: an author rule overrides it,
        // and an inherited value fills whatever it leaves unset. The heading sizes
        // must land here, before inheritance, or `font-size` is already inherited
        // from the body and every heading renders at body size.
        apply_tag_defaults(self.doc, id, &mut style);

        let tag_ns = tag_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);
        let inherit_clock = timing.then(std::time::Instant::now);
        self.inherit_props(&mut style, parent);
        let inherit_ns = inherit_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);

        let custom_clock = timing.then(std::time::Instant::now);
        self.inherit_custom(&mut style, parent);
        let custom_ns = custom_clock.map_or(0, |t| t.elapsed().as_nanos() as u64);

        // Clock reads per element, only when the split was asked for: a normal
        // frame reads one flag and takes no clock read at all.
        let match_started = timing.then(std::time::Instant::now);
        let matched = self.match_rules(id);
        let match_ns = match_started.map_or(0, |t| t.elapsed().as_nanos() as u64);

        let apply_started = timing.then(std::time::Instant::now);
        self.apply_matched(&mut style, parent, &matched.rules);
        self.apply_inline(&mut style, parent, id);
        self.apply_keyframes(&mut style);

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
        crate::fonts::drop_unloaded_font_family(&mut style, self.sheet);

        // A property that changed since the last cascade walks to its new value
        // instead of jumping; the style the rest of the engine reads is the one
        // written here (see `transition.rs`).
        crate::transition::apply(id, &mut style);

        // A Web Animation's sampled value is the last word: a page's animation
        // wins over the sheet and over a transition of the same property, as
        // the animation origin sits above both (ADR 0081).
        crate::animation_override::apply(id, &mut style);

        let apply_ns = apply_started.map_or(0, |t| t.elapsed().as_nanos() as u64);
        if timing {
            crate::timing::add(match_ns, apply_ns, tag_ns, inherit_ns, custom_ns);
            crate::timing::add_match(matched.candidate_rules, matched.selector_tests);
        }
        style
    }

    /// Start from inherited properties. Only a property nobody set yet inherits:
    /// overwriting would replace the user agent's heading size with the body's.
    fn inherit_props(&self, style: &mut ComputedStyle, parent: Option<&ComputedStyle>) {
        let Some(p) = parent else { return };
        for prop in INHERITED {
            if style.get(prop).is_none() {
                if let Some(v) = p.get(prop) {
                    style.set(prop, v.clone());
                }
            }
        }
    }

    /// Custom properties (`--*`) inherit too, and a registered property with
    /// `inherits: false` must not reach the child. A registered property nothing
    /// set then takes its `initial-value`: the lowest priority there is, so it
    /// runs before the author rules.
    fn inherit_custom(&self, style: &mut ComputedStyle, parent: Option<&ComputedStyle>) {
        // The map is shared with the parent, not copied: a sheet that registers
        // no property pays nothing here.
        if let Some(p) = parent {
            style.inherit_custom(p);
            if !self.sheet.properties.is_empty() {
                for (name, reg) in self.sheet.properties.iter() {
                    if !reg.inherits && style.get(name).is_some() {
                        style.forget_custom(name);
                    }
                }
            }
        }
        for (name, reg) in self.sheet.properties.iter() {
            if style.get(name).is_some() {
                continue;
            }
            if let Some(initial) = &reg.initial_value {
                let value = crate::value::parse_value(initial)
                    .unwrap_or_else(|| Value::Raw(initial.clone()));
                style.set(name, value);
            }
        }
    }

    /// Match the sheet's rules against `id`, in the order the index lists them.
    ///
    /// A rule that declares nothing the element can see -- a `@media` that does
    /// not hold, a `@container` the layout stage did not measure, a `@scope`
    /// with no matching ancestor -- is skipped before its selectors are tested.
    fn match_rules(&self, id: NodeId) -> Matched {
        let doc = self.doc;
        // Match rules into an ordered list of (rule, specificity, pseudo), then
        // let `apply_matched` apply their declarations twice: normal first,
        // `!important` after, so important declarations win regardless of
        // specificity. This replaces a per-declaration String allocation and a
        // per-element sort.
        let mut matched: Vec<(usize, (u32, u32, u32), u8)> = Vec::new();
        let subject_tag = doc.node(id).tag();
        let subject_id = doc.node(id).attributes().get("id");
        let class_attr = doc.node(id).attributes().get("class").unwrap_or("");
        let subject_classes: Vec<&str> = class_attr.split_ascii_whitespace().collect();
        let mut candidate_rules = 0u64;
        let mut selector_tests = 0u64;
        for rule_idx in self.index.candidates(subject_tag, subject_id, &subject_classes) {
            candidate_rules += 1;
            let rule = &self.sheet.rules[rule_idx];
            if let Some(queries) = &rule.media {
                // Every enclosing @media must match; inside one query, every
                // feature it names must hold.
                if !queries.iter().all(|q| q.matches_media(self.media)) {
                    continue;
                }
            }
            // A `@container` rule needs the subject's nearest container, which only
            // the layout stage can measure; `@scope` needs a matching ancestor.
            if let Some(queries) = &rule.container {
                if !queries
                    .iter()
                    .all(|q| container_query_holds(doc, id, q, self.containers))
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
                    matched.push((rule_idx, selector.specificity(), pseudo_code(selector)));
                    break; // one matching selector per rule is enough
                }
            }
        }
        Matched {
            rules: matched,
            candidate_rules,
            selector_tests,
        }
    }

    /// Apply the matched declarations, normal first and `!important` after.
    fn apply_matched(
        &self,
        style: &mut ComputedStyle,
        parent: Option<&ComputedStyle>,
        matched: &[(usize, (u32, u32, u32), u8)],
    ) {
        let sheet = self.sheet;
        // Normal declarations: an unlayered rule (`layer == u32::MAX`) beats every
        // layer, a later layer beats an earlier one, then specificity and source
        // order decide inside what is left.
        let mut normal = matched.to_vec();
        normal.sort_by(|a, b| {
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
        let mut important_order = normal.clone();
        important_order.sort_by(|a, b| {
            sheet.rules[b.0]
                .layer
                .cmp(&sheet.rules[a.0].layer)
                .then(a.1.cmp(&b.1))
                .then(a.0.cmp(&b.0))
        });
        for (order, important) in [(&normal, false), (&important_order, true)] {
            for &(rule_idx, _, pseudo) in order {
                // A rule for a pseudo-element styles that box, so its declarations
                // are stored under a per-pseudo key and never touch the element's
                // own value.
                let prefix = (pseudo != 0).then(|| pseudo_prefix(pseudo));
                for decl in &sheet.rules[rule_idx].declarations {
                    if decl.important != important {
                        continue;
                    }
                    match prefix {
                        None => apply_declaration(style, parent, &decl.name, decl.value.clone()),
                        Some(prefix) => {
                            let name = format!("{prefix}{}", decl.name);
                            apply_declaration(style, parent, &name, decl.value.clone());
                        }
                    }
                }
            }
        }
    }

    /// Inline `style` declarations are author-level and win over the sheet — when
    /// the document's policy allows them at all.
    fn apply_inline(&self, style: &mut ComputedStyle, parent: Option<&ComputedStyle>, id: NodeId) {
        if !inline_styles() {
            return;
        }
        let Some(inline) = self.doc.node(id).attributes().get("style") else {
            return;
        };
        for decl in crate::parser::parse_inline_style(inline) {
            apply_declaration(style, parent, &decl.name, decl.value);
        }
    }

    /// Apply the final (100%/to) keyframe state for elements with animation-name.
    fn apply_keyframes(&self, style: &mut ComputedStyle) {
        let anim_name = match style.get("animation-name") {
            Some(Value::Ident(s)) => Some(s.clone()),
            Some(Value::Raw(s)) => Some(s.clone()),
            _ => None,
        };
        let Some(name) = anim_name else { return };
        let Some(frames) = self.sheet.keyframes.get(&name) else {
            return;
        };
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
        let easing = match style.get("animation-timing-function") {
            Some(Value::Ident(s)) | Some(Value::Raw(s)) => Some(s.clone()),
            _ => None,
        };
        let linear = ((progress - lo.0) / span).clamp(0.0, 1.0);
        let f = ease(easing.as_deref(), linear);
        for d in &lo.1 {
            let v = if let Some(hd) = hi.1.iter().find(|x| x.name == d.name) {
                interp_value(&d.value, &hd.value, f)
            } else { d.value.clone() };
            style.set(&d.name, v);
        }
    }

    /// Walk one element and its children, pre-order, so a parent is computed
    /// before the children that inherit from it.
    fn compute_subtree(
        &self,
        id: NodeId,
        parent: Option<&ComputedStyle>,
        out: &mut HashMap<NodeId, ComputedStyle>,
    ) {
        let style = self.compute_one(id, parent);
        for &child in self.doc.node(id).children() {
            if self.doc.node(child).kind() == NodeKind::Element {
                self.compute_subtree(child, Some(&style), out);
            }
        }
        // Move the style into the map: children already borrowed it, so no clone.
        out.insert(id, style);
    }
}

/// The pseudo-element a selector's subject compound names, as the small code the
/// per-pseudo keys are built from; `0` means the element itself.
fn pseudo_code(selector: &Selector) -> u8 {
    selector
        .compounds
        .last()
        .and_then(|c| {
            c.pseudos.iter().find_map(|p| match p.as_str() {
                "before" => Some(1u8),
                "after" => Some(2u8),
                "marker" => Some(3u8),
                "placeholder" => Some(4u8),
                "first-line" => Some(5u8),
                "first-letter" => Some(6u8),
                "selection" => Some(7u8),
                "backdrop" => Some(8u8),
                _ => None,
            })
        })
        .unwrap_or(0)
}

/// The key prefix one pseudo-element's declarations are stored under.
fn pseudo_prefix(code: u8) -> &'static str {
    match code {
        1 => "__before:",
        2 => "__after:",
        3 => "__marker:",
        4 => "__placeholder:",
        5 => "__first-line:",
        6 => "__first-letter:",
        8 => "__backdrop:",
        _ => "__selection:",
    }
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
pub fn ease(name: Option<&str>, t: f32) -> f32 {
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
