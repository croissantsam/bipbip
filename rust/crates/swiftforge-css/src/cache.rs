//! Reusing computed styles across frames.
//!
//! Every frame used to restyle every element. On a real page the cascade is the
//! largest stage of a mutation frame, and most mutations do not change anything a
//! selector can read: a counter, a clock, a status line. This module keeps last
//! frame's styles and returns them untouched when the document's *style inputs*
//! did not move.
//!
//! The caller supplies a « revision » of those inputs: the document's own counter,
//! bumped by attribute writes and structural changes and **not** by text.
//! Selectors cannot see text, so a text-only update reuses every style, while an
//! attribute, class, `style` or structure change is a miss and restyles the
//! document the old way. The counter is a load, not a hash: the first version
//! of this cache hashed the whole tree per frame and lost more than it saved.
//!
//! A per-subtree cache was measured first and rejected: every attribute change
//! lands in the parent's child list, which invalidates all siblings anyway, and
//! the per-node bookkeeping made the miss path 25 % slower
//! (`docs/performance/frame-stages.md`, 2026-12-10). This version costs one hash
//! pass on a miss and nothing but two compares on a hit.
//!
//! The caller also passes a `context` hash for what is outside the tree (media,
//! hover, focus, inline policy, sheet, animation clock). A sheet that uses
//! `:has()` reads descendants, so the caller disables reuse for it.

use std::collections::HashMap;

use swiftforge_dom::{Document, NodeId};

use crate::cascade::ComputedStyle;
use crate::stylesheet::{ContainerSize, MediaContext, Stylesheet};



/// A hash of everything outside the element tree that can change a style: the
/// media, the hover and focus chains, the open popover, the inline-style policy,
/// the sheet and the animation clock.
///
/// The caller supplies the parts only it knows. `sheet_revision` must change
/// whenever the stylesheet is re-parsed; `anim_ms` may be 0 when the sheet
/// declares no keyframes.
pub fn context_hash(
    media: &MediaContext,
    hover: Option<&[NodeId]>,
    focus: Option<&[NodeId]>,
    popover: Option<NodeId>,
    inline_allowed: bool,
    sheet_revision: u64,
    anim_ms: f32,
) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    media.width.to_bits().hash(&mut h);
    media.height.to_bits().hash(&mut h);
    media.print.hash(&mut h);
    media.prefers_dark.hash(&mut h);
    media.prefers_reduced_motion.hash(&mut h);
    media.prefers_contrast.hash(&mut h);
    media.forced_colors.hash(&mut h);
    hover.hash(&mut h);
    focus.hash(&mut h);
    popover.hash(&mut h);
    inline_allowed.hash(&mut h);
    sheet_revision.hash(&mut h);
    anim_ms.to_bits().hash(&mut h);
    h.finish()
}

/// Last frame's styles, kept so a frame that changes no style input needs none.
#[derive(Default)]
pub struct StyleCache {
    styles: HashMap<NodeId, ComputedStyle>,
    /// Signature and context the stored styles were computed from.
    key: Option<(u64, u64)>,
}

impl StyleCache {
    /// The styles of the document, up to date after [`refresh`](Self::refresh).
    pub fn styles(&self) -> &HashMap<NodeId, ComputedStyle> {
        &self.styles
    }

    /// Forget everything. The next refresh restyles the whole document.
    pub fn clear(&mut self) {
        self.styles.clear();
        self.key = None;
    }

    /// Bring the stored styles up to date.
    ///
    /// `signature` is `Document::style_revision`: it changes when any element's
    /// attributes or position change, and not when only text does. `context`
    /// comes from the caller's own hash of the media, interaction state and
    /// sheet.
    /// `allow_reuse` is the caller's answer to "can a style depend on something
    /// the signature misses?" — a sheet with `:has()` passes false.
    pub fn refresh(
        &mut self,
        doc: &Document,
        sheet: &Stylesheet,
        media: &MediaContext,
        containers: &HashMap<NodeId, ContainerSize>,
        context: u64,
        signature: u64,
        allow_reuse: bool,
    ) {
        let key = (signature, context);
        if allow_reuse && self.key == Some(key) && !self.styles.is_empty() {
            // Nothing a selector can see has moved: the styles stand, and the
            // cascade counters report a frame that matched no rule, which is
            // what happened.
            crate::timing::reset();
            crate::timing::finish();
            return;
        }
        // The old styles die on every miss: on the Google fixture that is 585
        // computed styles, each with its own property map. Freeing them used to
        // be invisible inside the cascade stage, so it is timed separately.
        let previous = std::mem::take(&mut self.styles);
        let drop_clock = crate::timing::enabled().then(std::time::Instant::now);
        drop(previous);
        let drop_ns = drop_clock.map(|t| t.elapsed().as_nanos() as u64);
        self.styles = crate::cascade::cascade_with_container(doc, sheet, media, containers);
        if let Some(ns) = drop_ns {
            // The walk reset and published its own totals; this adds the freeing
            // that happened before it and publishes the sum.
            crate::timing::add_spare(ns);
            crate::timing::finish();
        }
        self.key = if allow_reuse { Some(key) } else { None };
    }
}
