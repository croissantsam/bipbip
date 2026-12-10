//! Attribute storage. Small, ordered, case-insensitive lookup by name.

use std::cell::Cell;
use std::rc::Rc;

/// Ordered attribute list for an element.
///
/// `rev` is the document's style revision, shared with every node of that
/// document. A write bumps it, which is how the style cache knows that a
/// selector's answer may have changed without hashing the tree. An `Attributes`
/// built outside a document carries none, and writes are then just writes.
#[derive(Debug, Clone, Default)]
pub struct Attributes {
    entries: Vec<(String, String)>,
    rev: Option<Rc<Cell<u64>>>,
}

impl Attributes {
    pub fn new() -> Self {
        Attributes::default()
    }

    /// Share the document's style revision, so a write can bump it.
    pub(crate) fn attach_revision(&mut self, rev: Rc<Cell<u64>>) {
        self.rev = Some(rev);
    }

    fn bump(&self) {
        if let Some(rev) = &self.rev {
            rev.set(rev.get().wrapping_add(1));
        }
    }

    pub fn set(&mut self, name: String, value: String) {
        self.bump();
        if let Some(e) = self.entries.iter_mut().find(|(n, _)| *n == name) {
            e.1 = value;
        } else {
            self.entries.push((name, value));
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|(n, _)| n == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Class list split on ASCII whitespace.
    pub fn classes(&self) -> Vec<&str> {
        match self.get("class") {
            Some(c) => c.split_ascii_whitespace().collect(),
            None => Vec::new(),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.bump();
        self.entries.retain(|(n, _)| n != name);
    }
}