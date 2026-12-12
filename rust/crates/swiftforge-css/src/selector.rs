//! Selector representation and matching.
//!
//! Supported: type, class, id and universal selectors; the four combinators;
//! attribute selectors with every matching operator
//! (`=`, `~=`, `|=`, `^=`, `$=`, `*=`, plus the `i` flag); the structural
//! pseudo-classes (`:root`, `:first-child`, `:last-child`, `:only-child`,
//! `:empty`, `:nth-child(An+B)`, `:nth-last-child`, `:first-of-type`,
//! `:last-of-type`, `:only-of-type`, `:nth-of-type`, `:nth-last-of-type`);
//! the logical pseudo-classes (`:is()`, `:where()`, `:not()`, `:has()`);
//! the form states (`:checked`, `:disabled`, `:enabled`, `:required`,
//! `:optional`); and the interaction states (`:hover`, `:active`, `:focus`,
//! `:focus-visible`, `:focus-within`, `:target`) whose state the page sets
//! before each cascade. Matching walks right-to-left.

use std::cell::RefCell;
use std::collections::HashMap;

use swiftforge_dom::{Document, NodeId, NodeKind};

use crate::selector_state::{
    active_chain, focus_chain, hover_chain, scope_id, target_id,
};

/// The matching operator of an attribute selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttrOp {
    /// `[attr]` — the attribute exists, whatever its value is.
    Present,
    /// `[attr=value]`
    Equals,
    /// `[attr~=value]` — one of the space-separated words.
    Includes,
    /// `[attr|=value]` — the value, or a value starting with `value-`.
    DashMatch,
    /// `[attr^=value]`
    Prefix,
    /// `[attr$=value]`
    Suffix,
    /// `[attr*=value]`
    Substring,
}

/// One attribute selector, e.g. `[data-role~="note" i]`.
#[derive(Debug, Clone, PartialEq)]
pub struct AttrSelector {
    pub name: String,
    pub op: AttrOp,
    /// `None` for `[attr]`; `Some("")` is a real empty value (`[attr=""]`).
    pub value: Option<String>,
    /// `[... i]` compares ASCII case-insensitively.
    pub case_insensitive: bool,
}

impl AttrSelector {
    fn matches_value(&self, actual: &str) -> bool {
        let want = match &self.value {
            Some(v) => v,
            None => return true,
        };
        if self.case_insensitive {
            let actual = actual.to_ascii_lowercase();
            let want = want.to_ascii_lowercase();
            return self.compare(&actual, &want);
        }
        self.compare(actual, want)
    }

    fn compare(&self, actual: &str, want: &str) -> bool {
        match self.op {
            AttrOp::Present | AttrOp::Equals => actual == want,
            // An empty word never matches, as in CSS.
            AttrOp::Includes => {
                !want.is_empty() && actual.split_ascii_whitespace().any(|w| w == want)
            }
            AttrOp::DashMatch => {
                actual == want
                    || (!want.is_empty()
                        && actual.len() > want.len()
                        && actual.starts_with(want)
                        && actual.as_bytes()[want.len()] == b'-')
            }
            AttrOp::Prefix => !want.is_empty() && actual.starts_with(want),
            AttrOp::Suffix => !want.is_empty() && actual.ends_with(want),
            AttrOp::Substring => !want.is_empty() && actual.contains(want),
        }
    }
}

/// A compound selector: a sequence of simple selectors on one element.
#[derive(Debug, Clone, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pseudos: Vec<String>,
    /// Attribute selectors. `None` value means presence (`[attr]`).
    pub attrs: Vec<AttrSelector>,
}

impl Compound {
    fn matches(&self, doc: &Document, id: NodeId) -> bool {
        let node = doc.node(id);
        if node.kind() != NodeKind::Element {
            return false;
        }
        if let Some(tag) = &self.tag {
            if node.tag() != Some(tag.as_str()) {
                return false;
            }
        }
        if let Some(want) = &self.id {
            if node.attributes().get("id") != Some(want.as_str()) {
                return false;
            }
        }
        for class in &self.classes {
            let has = node
                .attributes()
                .get("class")
                .map(|s| s.split_ascii_whitespace().any(|c| c == class.as_str()))
                .unwrap_or(false);
            if !has {
                return false;
            }
        }
        for attr in &self.attrs {
            match node.attributes().get(&attr.name) {
                // `[attr]` — presence only, whatever the value is.
                None => return false,
                Some(actual) => {
                    if !attr.matches_value(actual) {
                        return false;
                    }
                }
            }
        }
        for pseudo in &self.pseudos {
            if !matches_pseudo(doc, id, pseudo) {
                return false;
            }
        }
        true
    }
}

/// Set the elements `:hover` matches: the element under the pointer, innermost
/// first, followed by its ancestors. `None` clears the pointer.
pub fn set_hover_chain(nodes: Option<Vec<NodeId>>) {
    hover_chain::set(nodes);
}

/// Set the elements `:focus` matches: the focused element followed by its
/// ancestors (which is also what `:focus-within` matches). `None` clears focus.
pub fn set_focus_chain(nodes: Option<Vec<NodeId>>) {
    focus_chain::set(nodes);
}

/// Set the elements `:active` matches (a pressed control and its ancestors).
pub fn set_active_chain(nodes: Option<Vec<NodeId>>) {
    active_chain::set(nodes);
}

/// Set the element `:popover-open` matches: the document's open popover, read
/// by the UA default that hides a popover until it opens. The page sets this
/// before every cascade, as it sets the hover chain.
pub fn set_popover_open(node: Option<NodeId>) {
    crate::selector_state::popover_open::set(node);
}

/// Set the element the document's URL fragment points at (`:target`).
pub fn set_target(node: Option<NodeId>) {
    target_id::set(node);
}

/// Set the element `:scope` matches. `None` means the document's root element,
/// which is the spec's default when no scoping root was named.
pub fn set_scope(node: Option<NodeId>) {
    scope_id::set(node);
}

fn is_hovered(id: NodeId) -> bool {
    hover_chain::contains(id)
}

fn is_focused(id: NodeId) -> bool {
    focus_chain::contains(id)
}

fn is_active(id: NodeId) -> bool {
    active_chain::contains(id)
}

fn is_target(id: NodeId) -> bool {
    target_id::get() == Some(id)
}

/// A link whose resolved `href` names a page in the session history. Only an
/// `a`/`area` with an `href` can be visited, as in CSS.
fn is_visited_link(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    if !matches!(node.tag(), Some("a") | Some("area")) {
        return false;
    }
    match node.attributes().get("href") {
        Some(href) => crate::selector_state::visited::matches(href),
        None => false,
    }
}

/// The session history `:visited` reads: the URL of the document being styled
/// (a relative `href` resolves against it) and the URLs that session visited.
/// The page sets this before every cascade, as it sets the hover chain.
pub fn set_visited_links(base: String, urls: std::rc::Rc<Vec<String>>) {
    crate::selector_state::visited::set(base, urls);
}

/// Forget the session history: no link matches `:visited`.
pub fn clear_visited_links() {
    crate::selector_state::visited::clear();
}

/// `:scope` — the element the caller named, or the document's root element when
/// it named none. That default is what a selector outside a scoped query means,
/// and it makes `:scope` the same element `:root` is on a plain document.
fn is_scope(doc: &Document, id: NodeId) -> bool {
    match scope_id::get() {
        Some(root) => root == id,
        None => doc.node(id).parent() == Some(doc.root()),
    }
}

/// The tags that lay out as a block container, the only boxes that have a first
/// line and a first letter.
fn is_block_container(doc: &Document, id: NodeId) -> bool {
    matches!(
        doc.node(id).tag().unwrap_or(""),
        "html"
            | "body"
            | "div"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "section"
            | "article"
            | "aside"
            | "nav"
            | "header"
            | "footer"
            | "main"
            | "blockquote"
            | "figure"
            | "figcaption"
            | "form"
            | "fieldset"
            | "table"
            | "td"
            | "th"
            | "caption"
            | "details"
            | "summary"
            | "address"
            | "pre"
    )
}

/// A box whose content is not its own text, so `::selection` has nothing to
/// paint on it.
fn is_replaced(doc: &Document, id: NodeId) -> bool {
    matches!(
        doc.node(id).tag().unwrap_or(""),
        "img"
            | "input"
            | "select"
            | "canvas"
            | "video"
            | "audio"
            | "iframe"
            | "object"
            | "embed"
            | "br"
    )
}

/// Element siblings of `id` in document order, plus its own position.
fn element_siblings(doc: &Document, id: NodeId) -> Option<(Vec<NodeId>, usize)> {
    let parent = doc.node(id).parent()?;
    let siblings: Vec<NodeId> = doc
        .node(parent)
        .children()
        .iter()
        .copied()
        .filter(|&c| doc.node(c).kind() == NodeKind::Element)
        .collect();
    let pos = siblings.iter().position(|&c| c == id)?;
    Some((siblings, pos))
}

/// Positions (1-based) of `id` among its siblings, filtered to elements of the
/// same tag when `same_type` is set.
fn sibling_positions(doc: &Document, id: NodeId, same_type: bool) -> Option<(usize, usize)> {
    let (siblings, pos) = element_siblings(doc, id)?;
    if !same_type {
        return Some((pos + 1, siblings.len()));
    }
    let tag = doc.node(id).tag()?.to_string();
    let same: Vec<NodeId> = siblings
        .into_iter()
        .filter(|&c| doc.node(c).tag() == Some(tag.as_str()))
        .collect();
    let index = same.iter().position(|&c| c == id)?;
    Some((index + 1, same.len()))
}

/// An `An+B` micro-syntax argument (`odd`, `even`, `2n+1`, `-n+3`, `4`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnB {
    pub a: i64,
    pub b: i64,
}

impl AnB {
    /// Parse `An+B`, allowing the whitespace CSS allows around the sign.
    pub fn parse(text: &str) -> Option<AnB> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let lower = compact.to_ascii_lowercase();
        match lower.as_str() {
            "odd" => return Some(AnB { a: 2, b: 1 }),
            "even" => return Some(AnB { a: 2, b: 0 }),
            _ => {}
        }
        let Some(n_at) = lower.find('n') else {
            let b = lower.parse::<i64>().ok()?;
            return Some(AnB { a: 0, b });
        };
        let (a_text, b_text) = (&lower[..n_at], &lower[n_at + 1..]);
        let a = match a_text {
            "" | "+" => 1,
            "-" => -1,
            other => other.parse::<i64>().ok()?,
        };
        let b = if b_text.is_empty() {
            0
        } else {
            // The sign is required before the offset (`2n+1`, `2n - 1`).
            b_text.parse::<i64>().ok()?
        };
        Some(AnB { a, b })
    }

    /// Does `index` (1-based) satisfy `index = a*k + b` for some `k >= 0`?
    pub fn matches(&self, index: usize) -> bool {
        let index = index as i64;
        if self.a == 0 {
            return index == self.b;
        }
        let diff = index - self.b;
        diff % self.a == 0 && diff / self.a >= 0
    }
}

/// Evaluate a supported pseudo-class on a node.
fn matches_pseudo(doc: &Document, id: NodeId, pseudo: &str) -> bool {
    match pseudo {
        "root" => doc.node(id).parent() == Some(doc.root()),
        "first-child" => sibling_positions(doc, id, false)
            .map(|(pos, _)| pos == 1)
            .unwrap_or(false),
        "last-child" => sibling_positions(doc, id, false)
            .map(|(pos, total)| pos == total)
            .unwrap_or(false),
        "only-child" => sibling_positions(doc, id, false)
            .map(|(_, total)| total == 1)
            .unwrap_or(false),
        "first-of-type" => sibling_positions(doc, id, true)
            .map(|(pos, _)| pos == 1)
            .unwrap_or(false),
        "last-of-type" => sibling_positions(doc, id, true)
            .map(|(pos, total)| pos == total)
            .unwrap_or(false),
        "only-of-type" => sibling_positions(doc, id, true)
            .map(|(_, total)| total == 1)
            .unwrap_or(false),
        "empty" => is_empty_element(doc, id),
        "hover" => is_hovered(id),
        "focus" | "focus-visible" | "focus-within" => is_focused(id),
        "active" => is_active(id),
        "target" => is_target(id),
        "scope" => is_scope(doc, id),
        "visited" => is_visited_link(doc, id),
        // `:popover-open` — the one popover the page opened and has not hidden.
        "popover-open" => crate::selector_state::popover_open::is(id),
        "checked" => {
            let tag = doc.node(id).tag().unwrap_or("");
            let attrs = doc.node(id).attributes();
            matches!(tag, "input" | "option")
                && (attrs.get("checked").is_some() || attrs.get("selected").is_some())
        }
        "disabled" => is_form_control(doc, id) && doc.node(id).attributes().get("disabled").is_some(),
        "enabled" => is_form_control(doc, id) && doc.node(id).attributes().get("disabled").is_none(),
        "required" => {
            is_form_control(doc, id)
                && doc.node(id).attributes().get("required").is_some()
                && doc.node(id).attributes().get("disabled").is_none()
        }
        "optional" => {
            is_form_control(doc, id)
                && doc.node(id).attributes().get("required").is_none()
                && doc.node(id).attributes().get("disabled").is_none()
        }
        "" => true,                 // empty pseudo (from "::") — no-op
        "before" | "after" => true, // pseudo-elements: match the originating element
        // `::marker` exists only on a list item, and `::placeholder` only on a
        // control that has one. Any other element gets neither: the rule must
        // not style a box that is not there. A `display: list-item` element that
        // is not an `li` is not covered yet (see css.md).
        "marker" => doc.node(id).tag() == Some("li"),
        "placeholder" => matches!(doc.node(id).tag(), Some("input") | Some("textarea")),
        // `::first-line` and `::first-letter` box exists inside a block
        // container only: an inline span has no first line of its own, so a rule
        // that names one reaches nothing rather than applying to the whole line.
        "first-line" | "first-letter" => is_block_container(doc, id),
        // `::selection` paints an element's highlighted text, and a replaced box
        // (an image, a control's own box) has no text of its own to highlight.
        "selection" => !is_replaced(doc, id),
        // `::backdrop` is the sheet a modal dialog dims the page with; it exists
        // only behind a dialog that is open.
        "backdrop" => {
            doc.node(id).tag() == Some("dialog")
                && doc.node(id).attributes().get("open").is_some()
        }
        _ => {
            if let Some(inner) = argument(pseudo, "nth-child") {
                return nth_matches(doc, id, inner, false, false);
            }
            if let Some(inner) = argument(pseudo, "nth-last-child") {
                return nth_matches(doc, id, inner, false, true);
            }
            if let Some(inner) = argument(pseudo, "nth-of-type") {
                return nth_matches(doc, id, inner, true, false);
            }
            if let Some(inner) = argument(pseudo, "nth-last-of-type") {
                return nth_matches(doc, id, inner, true, true);
            }
            if let Some(inner) = argument(pseudo, "not") {
                return !selector_list(inner).iter().any(|s| s.matches(doc, id));
            }
            if let Some(inner) = argument(pseudo, "is") {
                return selector_list(inner).iter().any(|s| s.matches(doc, id));
            }
            if let Some(inner) = argument(pseudo, "where") {
                return selector_list(inner).iter().any(|s| s.matches(doc, id));
            }
            if let Some(inner) = argument(pseudo, "has") {
                return has_relative(doc, id, inner);
            }
            false
        }
    }
}

/// The argument of `name(...)`, with the closing parenthesis removed.
fn argument<'a>(pseudo: &'a str, name: &str) -> Option<&'a str> {
    let rest = pseudo.strip_prefix(name)?.strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn is_form_control(doc: &Document, id: NodeId) -> bool {
    matches!(
        doc.node(id).tag().unwrap_or(""),
        "input" | "button" | "select" | "textarea" | "option" | "optgroup" | "fieldset"
    )
}

/// `:empty` — no element children and no text (comments and processing
/// instructions do not count, but whitespace text does, as in CSS).
fn is_empty_element(doc: &Document, id: NodeId) -> bool {
    for &child in doc.node(id).children() {
        match doc.node(child).kind() {
            NodeKind::Element => return false,
            NodeKind::Text => {
                if doc.node(child).text().map(|t| !t.is_empty()).unwrap_or(false) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn nth_matches(doc: &Document, id: NodeId, inner: &str, same_type: bool, from_end: bool) -> bool {
    let Some(anb) = AnB::parse(inner) else {
        return false;
    };
    let Some((pos, total)) = sibling_positions(doc, id, same_type) else {
        return false;
    };
    let index = if from_end { total - pos + 1 } else { pos };
    anb.matches(index)
}

/// `:has(relative-selector-list)`: does the element have a descendant, child or
/// sibling matching one of the selectors?
fn has_relative(doc: &Document, id: NodeId, inner: &str) -> bool {
    let inner = inner.trim();
    let (combinator, rest) = match inner.chars().next() {
        Some('>') => (Combinator::Child, inner[1..].trim()),
        Some('+') => (Combinator::AdjacentSibling, inner[1..].trim()),
        Some('~') => (Combinator::GeneralSibling, inner[1..].trim()),
        _ => (Combinator::Descendant, inner),
    };
    let selectors = selector_list(rest);
    if selectors.is_empty() {
        return false;
    }
    let hit = |candidate: NodeId| selectors.iter().any(|s| s.matches(doc, candidate));
    match combinator {
        Combinator::Descendant => doc
            .descendants(id)
            .into_iter()
            .any(|d| d != id && hit(d)),
        Combinator::Child => doc
            .node(id)
            .children()
            .iter()
            .copied()
            .filter(|&c| doc.node(c).kind() == NodeKind::Element)
            .any(hit),
        Combinator::AdjacentSibling => next_element_sibling(doc, id).map(hit).unwrap_or(false),
        Combinator::GeneralSibling => match element_siblings(doc, id) {
            Some((siblings, pos)) => siblings[pos + 1..].iter().copied().any(hit),
            None => false,
        },
    }
}

thread_local! {
    /// Selector lists written inside `:is()`, `:where()`, `:not()` and `:has()`,
    /// parsed once per stylesheet instead of once per element.
    static INNER_LISTS: RefCell<HashMap<String, Vec<Selector>>> = RefCell::new(HashMap::new());
}

/// Parse a selector list, memoizing the result for functional pseudo-classes.
fn selector_list(text: &str) -> Vec<Selector> {
    if let Some(cached) = INNER_LISTS.with(|c| c.borrow().get(text).cloned()) {
        return cached;
    }
    let parsed = crate::parser::parse_selector_list(text);
    INNER_LISTS.with(|c| c.borrow_mut().insert(text.to_string(), parsed.clone()));
    parsed
}

fn next_element_sibling(doc: &Document, id: NodeId) -> Option<NodeId> {
    let (siblings, pos) = element_siblings(doc, id)?;
    siblings.get(pos + 1).copied()
}

/// A combinator between two compounds in a selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

/// A full selector: compounds separated by combinators.
#[derive(Debug, Clone)]
pub struct Selector {
    /// Left-to-right compounds; the last is the subject.
    pub compounds: Vec<Compound>,
    /// Combinators between compounds[i] and compounds[i+1].
    /// Length is compounds.len().saturating_sub(1).
    pub combinators: Vec<Combinator>,
}

impl Selector {
    /// Specificity (a=id, b=class/attr/pseudo-class, c=type/pseudo-element).
    ///
    /// `:where()` contributes nothing, `:is()`/`:not()`/`:has()` carry the
    /// specificity of their most specific argument, and a pseudo-element counts
    /// as a type.
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut a = 0;
        let mut b = 0;
        let mut c = 0;
        for comp in &self.compounds {
            if comp.id.is_some() {
                a += 1;
            }
            b += comp.classes.len() as u32;
            b += comp.attrs.len() as u32;
            for pseudo in &comp.pseudos {
                let (na, nb, nc) = pseudo_specificity(pseudo);
                a += na;
                b += nb;
                c += nc;
            }
            if comp.tag.is_some() {
                c += 1;
            }
        }
        (a, b, c)
    }

    /// Does this selector match `id` in `doc`?
    pub fn matches(&self, doc: &Document, id: NodeId) -> bool {
        if self.compounds.is_empty() {
            return false;
        }
        self.matches_from(doc, id, self.compounds.len() - 1)
    }

    fn matches_from(&self, doc: &Document, id: NodeId, idx: usize) -> bool {
        if !self.compounds[idx].matches(doc, id) {
            return false;
        }
        if idx == 0 {
            return true;
        }
        let comb = self
            .combinators
            .get(idx - 1)
            .copied()
            .unwrap_or(Combinator::Descendant);

        match comb {
            Combinator::Descendant => {
                let mut ancestor = doc.node(id).parent();
                while let Some(a) = ancestor {
                    if self.matches_from(doc, a, idx - 1) {
                        return true;
                    }
                    ancestor = doc.node(a).parent();
                }
                false
            }
            Combinator::Child => {
                if let Some(p) = doc.node(id).parent() {
                    self.matches_from(doc, p, idx - 1)
                } else {
                    false
                }
            }
            Combinator::AdjacentSibling => {
                if let Some(prev) = prev_element_sibling(doc, id) {
                    self.matches_from(doc, prev, idx - 1)
                } else {
                    false
                }
            }
            Combinator::GeneralSibling => {
                // any earlier sibling
                if let Some(parent) = doc.node(id).parent() {
                    let children = doc.node(parent).children();
                    let mut found = false;
                    for &c in children {
                        if c == id {
                            break;
                        }
                        if self.matches_from(doc, c, idx - 1) {
                            found = true;
                            break;
                        }
                    }
                    found
                } else {
                    false
                }
            }
        }
    }
}

/// The specificity a single pseudo-class contributes.
fn pseudo_specificity(pseudo: &str) -> (u32, u32, u32) {
    if argument(pseudo, "where").is_some() {
        return (0, 0, 0);
    }
    for name in ["is", "not", "has"] {
        if let Some(inner) = argument(pseudo, name) {
            return selector_list(inner)
                .iter()
                .map(|s| s.specificity())
                .max()
                .unwrap_or((0, 0, 0));
        }
    }
    if pseudo == "before" || pseudo == "after" {
        return (0, 0, 1);
    }
    if pseudo.is_empty() {
        return (0, 0, 0);
    }
    // Every other pseudo-class (`:root`, `:hover`, `:nth-child(...)`, …) counts
    // as a class, exactly like CSS's (0,1,0).
    (0, 1, 0)
}

/// Find the previous element sibling of `id`.
fn prev_element_sibling(doc: &Document, id: NodeId) -> Option<NodeId> {
    let (siblings, pos) = element_siblings(doc, id)?;
    pos.checked_sub(1).and_then(|p| siblings.get(p).copied())
}

/// Convenience: does `selector` match `id`?
pub fn matches_selector(doc: &Document, selector: &Selector, id: NodeId) -> bool {
    selector.matches(doc, id)
}
