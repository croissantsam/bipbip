//! The cascade stage: the document's CSS, the sheet, the media context and the
//! computed styles of every node, plus the counters that say where the stage
//! spent its time.

use swiftforge_css::parse_stylesheet;

use super::super::images::canvas_background_color;
use super::super::*;
use super::ms_since;

/// What the cascade stage reported, for the frame's stage counters.
///
/// The six split counters are zero unless a caller turned the cascade timing
/// on; `css` is always measured, because collecting the `<style>` text rebuilds
/// the whole document's CSS on every frame.
pub(super) struct CascadeSplit {
    pub(super) candidates: u64,
    pub(super) selector_tests: u64,
    pub(super) matching: f64,
    pub(super) applying: f64,
    pub(super) tag_defaults: f64,
    pub(super) inheritance: f64,
    pub(super) custom_properties: f64,
    pub(super) css: f64,
}

/// A frame with its sheet parsed and its styles computed, handed to layout.
pub(super) struct StyledFrame {
    /// The styles, and the cache that keeps them across frames.
    pub(super) cache: swiftforge_css::StyleCache,
    /// The CSS text the sheet was parsed from, kept for the next frame's
    /// `sheet_cache`.
    pub(super) css: String,
    pub(super) sheet: swiftforge_css::Stylesheet,
    pub(super) split: CascadeSplit,
}

impl InteractivePage {
    /// Parse the document's CSS when it moved, then bring every node's computed
    /// style up to date.
    ///
    /// The cache is taken out of `self` so `&mut self` work can run while its
    /// styles are read; [`StyledFrame::cache`] hands it back to the caller.
    pub(super) fn cascade_frame(&mut self) -> StyledFrame {
        // Collecting the `<style>` text rebuilds the whole document's CSS on
        // every frame. It sits inside the cascade stage, so it is measured
        // separately: two clock reads a frame, and the question is whether this
        // is where the stage's unexplained time goes.
        let css_started = std::time::Instant::now();
        let css = self.collect_css();
        let cascade_css = ms_since(css_started);
        let sheet = match self.sheet_cache.take() {
            Some((text, sheet)) if text == css => sheet,
            _ => {
                let sheet = parse_stylesheet(&css);
                self.sheet_revision += 1;
                // A re-parsed sheet may declare different faces; each is
                // attempted once for this text.
                self.loaded_fonts.clear();
                // A `:has()` rule reads descendants, which the style cache's
                // fingerprints do not cover, so such a sheet keeps the full
                // cascade. The scan is conservative: a `:has(` in a comment or
                // a string only costs the reuse, never a wrong pixel.
                self.styles_reusable = !css.contains(":has(");
                sheet
            }
        };
        // The cascade drops a declared face it cannot paint, so a face this
        // document declares must be registered before any style is computed.
        self.register_font_faces(&sheet);
        let mut media =
            swiftforge_css::MediaContext::screen(self.viewport.width, self.viewport.height);
        media.prefers_dark = self.prefers_dark;
        // Styles are kept across frames and reused for every subtree whose
        // inputs did not move (see `swiftforge_css::StyleCache`).
        let anim_ms = self.created.elapsed().as_secs_f64() as f32 * 1000.0;
        // `:popover-open` follows the popover the last script or click opened:
        // the UA default hides a popover until then. It is part of the frame's
        // style inputs, so opening or closing one restyles the document.
        let popover = swiftforge_webapi::open_popover(0);
        swiftforge_css::set_popover_open(popover);
        let mut style_cache = std::mem::take(&mut self.style_cache);
        let context = swiftforge_css::context_hash(
            &media,
            self.hover_chain().as_deref(),
            self.focus_chain().as_deref(),
            popover,
            self.inline_styles_allowed(),
            self.sheet_revision,
            if sheet.keyframes.is_empty() { 0.0 } else { anim_ms },
        );
        // The document's own revision costs one load: attribute writes and
        // structural changes bump it, text does not, so a text-only frame is a
        // hit with no hashing anywhere. The borrow ends with the block: the
        // rest of the frame takes `&mut self`.
        {
            let doc = self.dom.borrow();
            let revision = doc.style_revision();
            style_cache.refresh(
                &doc,
                &sheet,
                &media,
                &std::collections::HashMap::new(),
                context,
                revision,
                self.styles_reusable,
            );
        }
        let split = swiftforge_css::last_cascade_split_ms();
        let (candidates, selector_tests) = swiftforge_css::last_match_counts();
        {
            let styles = style_cache.styles();
            // The canvas takes the root element's background, or the body's when
            // the root has none. A browser paints it over the whole viewport, so
            // a body shorter than the window does not leave white under its
            // content.
            self.canvas_background = canvas_background_color(&self.dom.borrow(), styles);
            // Hosts re-run this (expensive) pipeline on a timer only while
            // something actually animates.
            self.has_animations = styles.values().any(|s| s.get("animation-name").is_some());
        }
        let split = CascadeSplit {
            candidates,
            selector_tests,
            matching: split.matching,
            applying: split.applying,
            tag_defaults: split.tag_defaults,
            inheritance: split.inheritance,
            custom_properties: split.custom_properties,
            css: cascade_css,
        };
        StyledFrame {
            cache: style_cache,
            css,
            sheet,
            split,
        }
    }

    /// Every `<style>` element's text, in document order, or nothing when the
    /// document's CSP refuses inline styles.
    fn collect_css(&self) -> String {
        let allowed = self.inline_styles_allowed();
        let d = self.dom.borrow();
        let mut css = String::new();
        for id in d.descendants(d.root()) {
            if !allowed {
                if d.node(id).tag() == Some("style") && !self.inline_style_refusal.get() {
                    self.inline_style_refusal.set(true);
                    let directive = self
                        .style_policy
                        .as_ref()
                        .map(|policy| policy.directive())
                        .unwrap_or("style-src");
                    self.ctx.state.console.borrow_mut().push(format!(
                        "CSP: style element blocked by {directive} (missing 'unsafe-inline')"
                    ));
                }
                continue;
            }
            if d.node(id).tag() == Some("style") {
                css.push_str(&d.text_content(id));
                css.push('\n');
            }
        }
        css
    }
}
