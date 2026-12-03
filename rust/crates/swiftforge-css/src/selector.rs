//! Selector representation and matching.
//!
//! M1 supports: type, class, id, universal, and descendant combinators forming
//! a compound-to-compound chain. Matching walks right-to-left.

use swiftforge_dom::{Document, NodeId, NodeKind};

/// A compound selector: a sequence of simple selectors on one element.
#[derive(Debug, Clone, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pseudos: Vec<String>,
    /// Attribute selectors: `[name="value"]` or `[name]`.
    pub attrs: Vec<(String, String)>,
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
        for (name, value) in &self.attrs {
            match node.attributes().get(name) {
                Some(actual) if actual == value => {}
                _ => return false,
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

thread_local! {
    /// Elements `:hover` matches: the one under the pointer and its ancestors.
    /// The page sets this before every cascade (like the animation clock), so a
    /// later document can never inherit a stale pointer.
    static HOVERED: std::cell::RefCell<Option<Vec<NodeId>>> = const {
        std::cell::RefCell::new(None)
    };
}

/// Set the elements `:hover` matches: the element under the pointer, innermost
/// first, followed by its ancestors. `None` clears the pointer.
pub fn set_hover_chain(nodes: Option<Vec<NodeId>>) {
    HOVERED.with(|hovered| *hovered.borrow_mut() = nodes);
}

fn is_hovered(id: NodeId) -> bool {
    HOVERED.with(|hovered| {
        hovered
            .borrow()
            .as_ref()
            .map(|nodes| nodes.contains(&id))
            .unwrap_or(false)
    })
}

/// Evaluate a supported pseudo-class on a node.
fn matches_pseudo(doc: &Document, id: NodeId, pseudo: &str) -> bool {
    match pseudo {
        "root" => doc.node(id).parent() == Some(doc.root()),
        "first-child" => {
            if let Some(p) = doc.node(id).parent() {
                matches!(doc.node(p).children().first(), Some(&first) if first == id)
            } else {
                false
            }
        }
        "last-child" => {
            if let Some(p) = doc.node(id).parent() {
                matches!(doc.node(p).children().last(), Some(&last) if last == id)
            } else {
                false
            }
        }
        "hover" => is_hovered(id),
        // Not tracked yet: the pointer is, the keyboard's focus/active state and
        // visitedness are not.
        "focus" | "active" | "visited" | "checked" | "disabled" | "enabled" => false,
        "" => true, // empty pseudo (from "::") — no-op
        "before" | "after" => true, // pseudo-elements: match the originating element
        _ => {
            // :nth-child(N) — 1-based index among element siblings.
            if let Some(rest) = pseudo.strip_prefix("nth-child(") {
                if let Some(num) = rest.strip_suffix(')') {
                    if let Ok(want) = num.trim().parse::<usize>() {
                        if let Some(p) = doc.node(id).parent() {
                            let elems: Vec<NodeId> = doc.node(p).children().iter().copied()
                                .filter(|&c| doc.node(c).kind() == NodeKind::Element).collect();
                            return elems.iter().position(|&c| c == id).map(|i| i + 1) == Some(want);
                        }
                    }
                }
                return false;
            }
            // :not(simple-selector) — negate a tag/class/id match.
            if let Some(rest) = pseudo.strip_prefix("not(") {
                if let Some(inner) = rest.strip_suffix(')') {
                    let mut comp = Compound::default();
                    let tok = inner.trim();
                    if let Some(cls) = tok.strip_prefix('.') {
                        comp.classes.push(cls.to_string());
                    } else if let Some(idv) = tok.strip_prefix('#') {
                        comp.id = Some(idv.to_string());
                    } else {
                        comp.tag = Some(tok.to_ascii_lowercase());
                    }
                    return !comp.matches(doc, id);
                }
            }
            false
        }
    }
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
    /// Specificity (a=id, b=class/attr, c=type) for cascade ordering.
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut a = 0;
        let mut b = 0;
        let mut c = 0;
        for comp in &self.compounds {
            if comp.id.is_some() {
                a += 1;
            }
            b += comp.classes.len() as u32;
            if comp.tag.is_some() {
                c += 1;
            }
        }
        (a, b, c)
    }

    /// Does this selector match `id` in `doc`?
    pub fn matches(&self, doc: &Document, id: NodeId) -> bool {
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

/// Find the previous element sibling of `id`.
fn prev_element_sibling(doc: &Document, id: NodeId) -> Option<NodeId> {
    let parent = doc.node(id).parent()?;
    let children = doc.node(parent).children();
    let pos = children.iter().position(|&c| c == id)?;
    for &c in children[..pos].iter().rev() {
        if doc.node(c).kind() == NodeKind::Element {
            return Some(c);
        }
    }
    None
}

/// Convenience: does `selector` match `id`?
pub fn matches_selector(doc: &Document, selector: &Selector, id: NodeId) -> bool {
    selector.matches(doc, id)
}