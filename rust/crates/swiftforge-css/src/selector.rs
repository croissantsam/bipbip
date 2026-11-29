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
        // Unsupported pseudo-classes never match (documented gap).
        _ => false,
    }
}

/// A full selector: compounds separated by descendant combinators.
#[derive(Debug, Clone)]
pub struct Selector {
    /// Left-to-right compounds; the last is the subject.
    pub compounds: Vec<Compound>,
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
        // Descendant: some ancestor must match the remaining chain.
        let mut ancestor = doc.node(id).parent();
        while let Some(a) = ancestor {
            if self.matches_from(doc, a, idx - 1) {
                return true;
            }
            ancestor = doc.node(a).parent();
        }
        false
    }
}

/// Convenience: does `selector` match `id`?
pub fn matches_selector(doc: &Document, selector: &Selector, id: NodeId) -> bool {
    selector.matches(doc, id)
}