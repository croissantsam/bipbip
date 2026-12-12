//! The values a page's Web Animation puts over a computed style.
//!
//! The page samples its animations at every frame and hands the result here
//! before the cascade (`swiftforge-page`, ADR 0081). The cascade applies these
//! declarations at the end of each element's style, after transitions: CSS puts
//! the animation origin above the author's declarations, and an animation wins
//! over a transition of the same property.
//!
//! This module holds no animation: it carries one frame's sampled values and
//! forgets them when the page hands in the next frame's.

use std::cell::RefCell;
use std::collections::HashMap;

use swiftforge_dom::NodeId;

use crate::cascade::ComputedStyle;
use crate::value::Value;

thread_local! {
    static ROWS: RefCell<HashMap<NodeId, Vec<(String, Value)>>> =
        RefCell::new(HashMap::new());
}

/// Replace the sampled values the next cascade applies. The page calls this
/// before every render; an empty map (no animation) removes the effect.
pub fn set(rows: HashMap<NodeId, Vec<(String, Value)>>) {
    ROWS.with(|r| *r.borrow_mut() = rows);
}

/// Whether any element carries a sampled value this frame. The page reads this
/// to skip the style cache: the values are not part of the document, so the
/// cache's inputs cannot see a change in them.
pub fn has_values() -> bool {
    ROWS.with(|r| !r.borrow().is_empty())
}

/// Apply the values recorded for `id`, if any.
pub(crate) fn apply(id: NodeId, style: &mut ComputedStyle) {
    ROWS.with(|rows| {
        let rows = rows.borrow();
        let Some(values) = rows.get(&id) else {
            return;
        };
        for (name, value) in values {
            style.set(name, value.clone());
        }
    });
}
