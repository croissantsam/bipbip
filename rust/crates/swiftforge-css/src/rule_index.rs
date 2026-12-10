//! Which rules to test against an element, without testing all of them.
//!
//! Building the index walks every rule of the sheet once: on the Google fixture
//! that is 76 557 rules, and the build used to sit outside every counter, so the
//! cascade stage reported about 1.4 ms that no part accounted for
//! (`docs/performance/frame-stages.md`, 2026-12-10). The split now times it as
//! `build`, separately from the walk.

use crate::stylesheet::Stylesheet;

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
    pub(crate) fn candidates<'a>(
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
