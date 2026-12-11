//! Painting: style, layout, display list and pixels, the damage rectangle a
//! mutation costs, and the accelerated scroll path.

use swiftforge_css::parse_stylesheet;
use swiftforge_display::build_display_list_with;
use swiftforge_display::DisplayList;
use swiftforge_display::Rect;
use swiftforge_dom::NodeId;
use swiftforge_layout::layout_document_in_viewport;
use swiftforge_layout::LayoutBox;
use swiftforge_render::collect_text_runs_in_viewport;
use swiftforge_render::paint_tiles;
use swiftforge_render::Canvas;
use swiftforge_render::TextRun;
use super::*;
use super::images::add_canvas_paints;
use super::images::add_image_paints;
use super::images::canvas_background_color;
use super::svg::refresh_inline_svgs;

/// Milliseconds since `started`, for the per-stage counters the frame reports.
fn ms_since(started: std::time::Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

impl InteractivePage {
    /// The four stages of the last render.
    pub fn last_frame_stages(&self) -> FrameStages {
        self.frame_stages
    }

    /// Turn the cascade's match/apply split on for this thread.
    ///
    /// Off by default: a normal frame takes no clock read in the cascade and
    /// reports both counters as zero. Only a measurement host (the frame-stage
    /// test) should turn it on.
    pub fn set_cascade_timing(&self, on: bool) {
        swiftforge_css::set_cascade_timing_enabled(on);
    }
    /// The device-pixel region the last render actually repainted.
    ///
    /// `None` means the frame took the full path (first frame, resize, zoom, a
    /// scrolled document) or that nothing changed at all. Anything else is the
    /// region the display-list diff narrowed the work to, once `damage` clipped
    /// it to the canvas.
    pub fn last_damage(&self) -> Option<Rect> {
        self.frame_damage
    }
    /// Whether the last frame repainted the whole canvas.
    ///
    /// A host that patches the previous frame must read this before it trusts
    /// `last_damage()`: a frame can report no damage because its pixels did not
    /// move, or because it repainted everything. Only the first case may be
    /// patched.
    pub fn last_frame_is_full(&self) -> bool {
        self.frame_full
    }
    /// Recompute styles, layout, display list and pixels from the current DOM.
    pub fn render(&mut self) -> &Canvas {
        let mut marks = [std::time::Instant::now(); 5];
        // The frame this one replaces: a change that stays local is repainted
        // over its pixels instead of starting from an empty canvas.
        let previous_canvas = self.last_canvas.take();
        let previous_list = self.display_list.take();
        let previous_keys = std::mem::take(&mut self.display_keys);
        // A frame ends the load's pumping: hand the document a fresh timer
        // allowance, so a page that stays up keeps its animations and handlers
        // instead of running dry once the load has spent its thousand fires.
        self.ctx.renew_pump_allowance();
        // A frame boundary: run the `requestAnimationFrame` callbacks queued for
        // it before the cascade, so what they changed is what gets painted.
        self.run_animation_frame();
        swiftforge_css::set_anim_time(self.created.elapsed().as_secs_f64() as f32 * 1000.0);
        // `:hover` is a property of the document being cascaded, so the chain is
        // rebuilt from this page's DOM on every render rather than left behind
        // by whichever page rendered last.
        swiftforge_css::set_hover_chain(self.hover_chain());
        // Focus is a document property too, and the click that moved it may have
        // changed which `:focus` / `:focus-within` rules apply.
        swiftforge_css::set_focus_chain(self.focus_chain());
        // `style-src` without `'unsafe-inline'` suppresses `style` attributes;
        // `<style>` elements are skipped by `collect_css`.
        swiftforge_css::set_inline_styles(self.inline_styles_allowed());
        // Collecting the `<style>` text rebuilds the whole document's CSS on
        // every frame. It sits inside the cascade stage, so it is measured
        // separately: two clock reads a frame, and the question is whether this
        // is where the stage's unexplained time goes.
        let css_started = std::time::Instant::now();
        let css = self.collect_css();
        let cascade_css = css_started.elapsed().as_secs_f64() * 1000.0;
        let sheet = match self.sheet_cache.take() {
            Some((text, sheet)) if text == css => sheet,
            _ => {
                let sheet = parse_stylesheet(&css);
                self.sheet_revision += 1;
                // A `:has()` rule reads descendants, which the style cache's
                // fingerprints do not cover, so such a sheet keeps the full
                // cascade. The scan is conservative: a `:has(` in a comment or
                // a string only costs the reuse, never a wrong pixel.
                self.styles_reusable = !css.contains(":has(");
                sheet
            }
        };
        let mut media =
            swiftforge_css::MediaContext::screen(self.viewport.width, self.viewport.height);
        media.prefers_dark = self.prefers_dark;
        // Styles are kept across frames and reused for every subtree whose
        // inputs did not move (see `swiftforge_css::StyleCache`). The cache is
        // taken out of `self` so `&mut self` work can run while it is read.
        let anim_ms = self.created.elapsed().as_secs_f64() as f32 * 1000.0;
        let mut style_cache = std::mem::take(&mut self.style_cache);
        let context = swiftforge_css::context_hash(
            &media,
            self.hover_chain().as_deref(),
            self.focus_chain().as_deref(),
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
        let styles = style_cache.styles();
        // Where the cascade just paid: setup, matching, or writing.
        let split = swiftforge_css::last_cascade_split_ms();
        let (cascade_candidates, cascade_selector_tests) = swiftforge_css::last_match_counts();
        let (cascade_match, cascade_apply) = (split.matching, split.applying);
        let (cascade_tag, cascade_inherit, cascade_custom) =
            (split.tag_defaults, split.inheritance, split.custom_properties);
        // The canvas takes the root element's background, or the body's when the
        // root has none. A browser paints it over the whole viewport, so a body
        // shorter than the window does not leave white under its content.
        self.canvas_background = canvas_background_color(&self.dom.borrow(), &styles);
        // Hosts re-run this (expensive) pipeline on a timer only while
        // something actually animates.
        self.has_animations = styles.values().any(|s| s.get("animation-name").is_some());
        marks[1] = std::time::Instant::now();
        // Give <img> elements their intrinsic decoded size when the author did
        // not specify width/height, so a small icon is not stretched to the
        // container width (which produced a large black square).
        let layout_images_started = std::time::Instant::now();
        {
            let cache = swiftforge_render::image_cache();
            let cache = cache.lock().unwrap();
            let mut d = self.dom.borrow_mut();
            let ids: Vec<_> = d.descendants(d.root());
            for id in ids {
                if d.node(id).tag() != Some("img") {
                    continue;
                }
                let (src, has_w, has_h) = {
                    let n = d.node(id);
                    let a = n.attributes();
                    (
                        a.get("src").map(|s| s.to_string()),
                        a.contains("width"),
                        a.contains("height"),
                    )
                };
                let src = match src {
                    Some(s) => s,
                    None => continue,
                };
                if has_w && has_h {
                    continue;
                }
                if let Some((w, h, _)) = cache.get(&src) {
                    let n = d.node_mut(id);
                    if !has_w {
                        n.attributes_mut().set("width".to_string(), w.to_string());
                    }
                    if !has_h {
                        n.attributes_mut().set("height".to_string(), h.to_string());
                    }
                }
            }
        }
        let layout_images = ms_since(layout_images_started);
        let layout_tree_started = std::time::Instant::now();
        let mut root = {
            let d = self.dom.borrow();
            layout_document_in_viewport(&d, &styles, self.viewport.width, self.viewport.height)
        };
        let layout_tree = ms_since(layout_tree_started);
        // The frame has the styles it needs; hand the cache back to the page so
        // the next frame can reuse them.
        self.style_cache = style_cache;
        let layout_svg_started = std::time::Instant::now();
        refresh_inline_svgs(&self.dom.borrow(), &mut root);
        let layout_svg = ms_since(layout_svg_started);
        let layout_copy_started = std::time::Instant::now();
        self.layout = Some(root.clone());
        // A scroll container paints its content at its own offset and clips the
        // rest, which the document-scroll translation cannot express: the frame
        // paints a copy of the tree with those offsets applied. `layout` keeps
        // the unscrolled geometry the extent is measured from. The copy is a
        // local until the frame is built, so painting borrows no field.
        let scrolled_layout = if self.scroll_offsets.is_empty() {
            None
        } else {
            let mut scrolled = root.clone();
            crate::scroll::apply_scroll_offsets(&mut scrolled, &self.scroll_offsets);
            Some(scrolled)
        };
        let painted = scrolled_layout.as_ref().unwrap_or(&root);
        let layout_copy = ms_since(layout_copy_started);
        marks[2] = std::time::Instant::now();
        // Observers take their geometry from this frame and no other: publish
        // its boxes here, instead of letting the web API lay the document out a
        // second time (which would miss this cascade's CSP `style-src` policy,
        // external sheets and `matchMedia` decisions, and report rectangles no
        // one painted).
        self.layout_revision += 1;
        self.publish_layout_snapshot(self.layout_revision);
        // Nested documents first: they are laid out at their box size, and the
        // display list composites their pixels in tree order below.
        self.sync_frames(&root);
        let mut list = build_display_list_with(painted, &self.frame_paints());
        let mut keys = vec![0u64; list.items.len()];
        // Emit images from <img> elements backed by cached decoded RGBA.
        add_image_paints(painted, &mut list, &mut keys);
        // Canvas pixels come from the document's own contexts, so each op is
        // keyed by the version of the drawing state it was painted from.
        let canvases = self.ctx.canvas_snapshots();
        add_canvas_paints(painted, &mut list, &mut keys, &canvases);
        // The frame is built: keep the tree it painted so a hit test reads what
        // is on screen (`hit_root`), not the unscrolled geometry.
        self.painted_layout = scrolled_layout;
        // A frame's pixels are an image op like any other, and the diff compares
        // image ops by key. Without one, a repaint inside a frame would compare
        // equal to the previous frame and the page would keep the old pixels.
        for (i, item) in list.items.iter().enumerate() {
            if let swiftforge_display::Paint::Image {
                img_width,
                img_height,
                pixels,
                ..
            } = &item.paint
            {
                if let Some(frame) = self.frames.get(&NodeId(item.node)) {
                    keys[i] = image_key(
                        &format!("__frame_{}:{}", item.node, frame.version),
                        *img_width,
                        *img_height,
                        pixels.len(),
                    );
                }
            }
        }
        debug_assert_eq!(
            keys.len(),
            list.items.len(),
            "every op needs its key: the diff reads them by index"
        );
        self.display_items = list.items.len();
        // Full content height drives the host scroll range; never smaller than
        // the viewport (so there is nothing to scroll when content fits).
        self.content_height = list.content_bottom().max(self.viewport.height);
        // Keep the laid-out list around: scrolling only translates it, so it
        // can be re-rasterized without re-parsing CSS, re-running the cascade
        // or re-laying out (where nearly all of a real page's render time goes).
        self.list_viewport = (self.viewport.width as usize, self.viewport.height as usize);
        self.list_scroll = 0.0;
        self.sheet_cache = Some((css, sheet));
        self.scroll_pending = 0.0;
        let scale = self.device_scale;
        let (pw, ph) = (
            (self.viewport.width * scale).round() as usize,
            (self.viewport.height * scale).round() as usize,
        );
        let ms = |a: std::time::Instant, b: std::time::Instant| {
            b.duration_since(a).as_secs_f64() * 1000.0
        };
        // A frame that is the previous one plus a local change repaints only
        // that change onto the previous pixels. Anything else — a first frame,
        // a resize, a zoom, a scrolled document — keeps the full repaint below.
        let mut damaged = None;
        if self.scroll_y == 0.0 && self.last_canvas_scroll == 0.0 {
            if let (Some(canvas), Some(old)) = (previous_canvas, previous_list) {
                if canvas.width == pw && canvas.height == ph && canvas.scale == scale {
                    damaged = Some((canvas, old));
                }
            }
        }
        if let Some((mut canvas, old)) = damaged {
            marks[3] = std::time::Instant::now();
            self.frame_damage =
                changed_region(&old, &previous_keys, &list, &keys, scale, pw, ph);
            // No damage means the pixels did not move: the canvas is the
            // previous one, not a full repaint.
            self.frame_full = false;
            if let Some(region) = self.frame_damage {
                canvas.clear_rect(region);
                canvas.damage = Some(region);
                self.refresh_text_runs(&list);
                // `paint_tiles` keeps the serial pixels: it only splits the work
                // above 8 192 device pixels of damage, and returns 0 when it did
                // not. A 42x22 damage band stays serial.
                let _ = paint_tiles(&mut canvas, &list);
            }
            self.display_list = Some(list);
            self.display_keys = keys;
            self.last_canvas = Some(canvas);
            self.last_canvas_scroll = 0.0;
            self.frame_stages = FrameStages {
                cascade: ms(marks[0], marks[1]),
                cascade_candidates,
                cascade_selector_tests,
                cascade_match,
                cascade_apply,
                cascade_tag,
                cascade_inherit,
                cascade_custom,
                cascade_css,
                layout: ms(marks[1], marks[2]),
                layout_images,
                layout_tree,
                layout_svg,
                layout_copy,
                display: ms(marks[2], marks[3]),
                raster: ms(marks[3], std::time::Instant::now()),
            };
            let stages = self.frame_stages;
            self.add_frame_stages(stages);
            return self.last_canvas.as_ref().unwrap();
        }
        // A full render is not a scroll: the content may have changed anywhere,
        // so the next frame must not be built by shifting the previous one.
        self.frame_damage = None;
        self.frame_full = true;
        self.display_list = Some(list);
        self.display_keys = keys;
        self.last_canvas = None;
        marks[3] = std::time::Instant::now();
        // `redraw` paints and leaves its own raster time in `frame_stages`; the
        // reference it returns would keep `self` borrowed for the assignment.
        self.redraw();
        let raster = self.frame_stages.raster;
        self.frame_stages = FrameStages {
            cascade: ms(marks[0], marks[1]),
            cascade_candidates,
            cascade_selector_tests,
            cascade_match,
            cascade_apply,
            cascade_tag,
            cascade_inherit,
            cascade_custom,
            cascade_css,
            layout: ms(marks[1], marks[2]),
            layout_images,
            layout_tree,
            layout_svg,
            layout_copy,
            display: ms(marks[2], marks[3]),
            raster,
        };
        let stages = self.frame_stages;
        self.add_frame_stages(stages);
        self.last_canvas.as_ref().unwrap()
    }
    /// The text runs the host shapes for `list`, in device pixels.
    fn refresh_text_runs(&mut self, list: &DisplayList) {
        let scale = self.device_scale;
        self.text_runs =
            collect_text_runs_in_viewport(list, self.viewport.width, self.viewport.height);
        if scale != 1.0 {
            for run in &mut self.text_runs {
                run.x *= scale;
                run.baseline_y *= scale;
                run.font_size *= scale;
                run.letter_spacing *= scale;
                run.word_spacing *= scale;
                if let Some(clip) = &mut run.clip {
                    clip.rect.x *= scale;
                    clip.rect.y *= scale;
                    clip.rect.width *= scale;
                    clip.rect.height *= scale;
                    clip.radius *= scale;
                }
            }
        }
    }
    /// Re-rasterize the last layout at the current scroll offset.
    ///
    /// A scroll changes nothing but the vertical translation of the display
    /// list, so this skips stylesheet parsing, the cascade and layout entirely
    /// (~1.5 ms instead of ~35 ms on a real page). Falls back to a full
    /// [`render`](Self::render) when there is no layout yet or the viewport
    /// changed since it was built.
    pub fn redraw(&mut self) -> &Canvas {
        let vw = self.viewport.width as usize;
        let vh = self.viewport.height as usize;
        let scale = self.device_scale;
        let (w, h) = (
            (vw as f32 * scale).round() as usize,
            (vh as f32 * scale).round() as usize,
        );
        let max_scroll = (self.content_height - self.viewport.height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        let delta = self.list_scroll - self.scroll_y;
        self.list_scroll = self.scroll_y;
        // The cached frame can only be reused at the size it was built for.
        let reusable = self
            .last_canvas
            .as_ref()
            .is_some_and(|c| c.width == w && c.height == h);
        // Nothing moved: what is on screen is already the answer.
        if delta == 0.0 && reusable {
            self.frame_damage = None;
            self.frame_full = false;
            return self.last_canvas.as_ref().unwrap();
        }
        let mut list = match self.display_list.take() {
            Some(list) if self.list_viewport == (vw, vh) => list,
            other => {
                self.display_list = other;
                return self.render();
            }
        };
        // Scroll is quantized to whole device pixels. The canvas can only be
        // shifted by whole pixels, so the list is translated by exactly what the
        // copy moves and the leftover fraction waits in `scroll_pending` for the
        // next event: boxes, images and the host's text runs then all sit on the
        // same grid, and a slow trackpad scroll cannot drift.
        self.scroll_pending += -delta * scale;
        let step = self.scroll_pending.round() as i32;
        let rows = step.unsigned_abs() as usize;
        // A sticky box moves with the viewport, not with the content, and a
        // fixed box is anchored to it: shifting the pixels would leave them
        // behind, so such a frame is repainted instead of copied.
        let damage = if reusable && rows == 0 {
            // Less than half a device pixel of travel: nothing to paint, the
            // frame stays as it is and the offset waits for the next event.
            self.display_list = Some(list);
            self.frame_damage = None;
            self.frame_full = false;
            return self.last_canvas.as_ref().unwrap();
        } else if reusable && rows < h && !list.has_sticky_paint() && !list.has_fixed_paint() {
            self.scroll_pending -= step as f32;
            list.translate_y(-(step as f32) / scale);
            Some(rows)
        } else {
            // A jump, a first frame, or a viewport change repaints everything,
            // which accounts for the whole accumulated offset.
            list.translate_y(delta);
            self.scroll_pending = 0.0;
            None
        };
        // The list is in CSS pixels; the frame is rasterized at the display's
        // resolution, and the host's text runs are reported in those same
        // device pixels (its text scale is `raster / viewport`).
        // Only the runs the frame can show: shaping and drawing the rest would
        // make a scroll frame cost grow with the document, not the viewport.
        self.refresh_text_runs(&list);
        let raster_started = std::time::Instant::now();
        let mut canvas = match self.canvas_background {
            Some(bg) => Canvas::new_scaled_with_background(w, h, scale, bg),
            None => Canvas::new_scaled(w, h, scale),
        };
        // Scroll damage tracking: repainting the whole frame on every scroll is
        // what cost ~16 ms a frame at 2x on a loaded page, for content that did
        // not change. A scroll only reveals a strip, so the previous frame is
        // shifted into place and only that strip is painted.
        if let (Some(rows), Some(previous)) = (damage, self.last_canvas.take()) {
            // `step` is how far the content rises (positive when the page
            // scrolls down); the copy takes the opposite sign. The copy and the
            // list move by the same whole number of device pixels, so the copy
            // leaves exactly `rows` blank rows — no margin. The revealed strip
            // is at the bottom when the content rises, at the top when it falls.
            canvas.copy_scrolled(&previous, -step);
            let band_y = if step > 0 { (h - rows) as f32 } else { 0.0 };
            canvas.damage = Some(Rect {
                x: 0.0,
                y: band_y,
                width: w as f32,
                height: rows as f32,
            });
        }
        let _workers = paint_tiles(&mut canvas, &list);
        self.display_list = Some(list);
        self.last_canvas = Some(canvas);
        // A scroll built a new canvas from the previous one: a host holding the
        // old pixels cannot patch the band alone, because everything above or
        // below it moved. It is a full frame to any host.
        self.frame_damage = None;
        self.frame_full = true;
        self.last_canvas_scroll = self.scroll_y;
        self.frame_stages.raster = raster_started.elapsed().as_secs_f64() * 1000.0;
        self.last_canvas.as_ref().unwrap()
    }
    /// Scroll to `y` (CSS pixels) and re-rasterize from the cached layout.
    pub fn scroll_to(&mut self, y: f32) -> &Canvas {
        self.scroll_y = y.max(0.0);
        // A scroll moves the viewport without re-laying out: republish the same
        // boxes at the new offset so observers see the frame on screen.
        self.layout_revision += 1;
        self.publish_layout_snapshot(self.layout_revision);
        self.redraw()
    }
    /// Deliver pending `IntersectionObserver`/`ResizeObserver` entries from the
    /// frame this page last painted.
    pub fn flush_observers(&mut self) {
        let _ = self.ctx.flush_observers(&mut self.interp);
    }
    /// Hand the last layout's border boxes to the web API, which is the only
    /// place observers read geometry from.
    fn publish_layout_snapshot(&self, revision: u64) {
        fn walk(
            root: &LayoutBox,
            document: usize,
            out: &mut Vec<swiftforge_webapi::LayoutBoxRect>,
        ) {
            let rect = root.border_rect();
            out.push(swiftforge_webapi::LayoutBoxRect {
                document,
                node: root.node,
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            });
            for child in &root.children {
                walk(child, document, out);
            }
        }
        let mut boxes = Vec::new();
        if let Some(root) = &self.layout {
            walk(root, 0, &mut boxes);
        }
        self.ctx.set_layout_snapshot(swiftforge_webapi::LayoutSnapshot::new(
            revision,
            (self.viewport.width, self.viewport.height),
            (0.0, self.scroll_y),
            boxes,
        ));
    }
    /// Whether the host should keep drawing frames for this page: a CSS
    /// animation, an animation frame waiting to run, or a frame of its own that
    /// waits for one. The shell only ticks a page that answers `true`.
    ///
    /// A test runner that polls `requestAnimationFrame` (Speedometer's
    /// `waitForElement`) would otherwise stall after the load: its callbacks run
    /// at a frame boundary, and no frame was ever drawn again.
    pub fn has_animations(&self) -> bool {
        if self.has_animations {
            return true;
        }
        let timers = self.ctx.state.timers.borrow();
        if timers.has_raf() || timers.len() > 0 {
            return true;
        }
        drop(timers);
        self.frames.values().any(|frame| frame.page.has_animations())
    }
    /// Run the callbacks queued for this frame's `requestAnimationFrame`, then
    /// every timer that is due, then the microtasks they queued. The virtual
    /// clock moves one frame only when an animation frame was waiting.
    ///
    /// The shell only pumps a page it is drawing, so a page that waits on a
    /// timer between frames sleeps forever without this (Speedometer's runner
    /// awaits a timer between tests and stopped at the second one).
    fn run_animation_frame(&mut self) {
        // Callbacks that resume async work must hand control back to the host
        // rather than pump the loop to settlement: the work then continues in
        // the following frames, and the page stays responsive while it runs.
        let previous_pump = self.interp.pump_host_on_await;
        let previous_deadline = self.interp.microtask_deadline;
        self.interp.pump_host_on_await = false;
        self.interp.microtask_deadline =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(8));
        // The clock moves by the real time since the last frame, so a timer due
        // in 50 ms fires in about 50 ms of wall time, as in a browser.
        let elapsed = self.last_frame_at.elapsed().as_secs_f64() * 1000.0;
        self.last_frame_at = std::time::Instant::now();
        self.ctx
            .state
            .timers
            .borrow_mut()
            .advance_by(elapsed.min(250.0));
        if self.ctx.state.timers.borrow().has_raf() {
            let callbacks = self.ctx.state.timers.borrow_mut().take_raf();
            for cb in callbacks {
                if let Err(e) = self
                    .interp
                    .invoke(swiftforge_js::Value::Undefined, cb, Vec::new())
                {
                    self.ctx
                        .state
                        .console
                        .borrow_mut()
                        .push(format!("requestAnimationFrame: {e}"));
                }
            }
            let _ = self.interp.drain_microtasks();
        }
        // Timers, including those the frame's own document queued. Bounded by a
        // real-time slice: a page whose timer re-arms itself at 0 ms is due
        // again immediately, and a frame must still end.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
        let mut fired = 0u32;
        loop {
            if fired >= 5_000 || std::time::Instant::now() >= deadline {
                break;
            }
            let Some(cb) = self.ctx.pump_due_timer() else {
                break;
            };
            fired += 1;
            if let Err(e) = self
                .interp
                .invoke(swiftforge_js::Value::Undefined, cb, Vec::new())
            {
                self.ctx
                    .state
                    .console
                    .borrow_mut()
                    .push(format!("timer: {e}"));
            }
            let _ = self.interp.drain_microtasks();
        }
        self.interp.pump_host_on_await = previous_pump;
        self.interp.microtask_deadline = previous_deadline;
    }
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
    /// The display list the canvas was rasterized from (screen coordinates,
    /// scroll already applied). Identical lists paint identical pixels, so a
    /// renderer can use a diff of two lists as its damage.
    pub fn display_list(&self) -> Option<&DisplayList> {
        self.display_list.as_ref()
    }
    pub fn canvas(&self) -> Option<&Canvas> {
        self.last_canvas.as_ref()
    }
    /// Set the vertical scroll offset (CSS pixels). Clamped to the content
    /// range on the next `render()`.
    pub fn set_scroll(&mut self, y: f32) {
        self.scroll_y = y.max(0.0);
    }
    /// Current vertical scroll offset in CSS pixels.
    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }
    /// Full scrollable content height in CSS pixels (from the last render).
    pub fn content_height(&self) -> f32 {
        self.content_height
    }
    pub fn display_items(&self) -> usize {
        self.display_items
    }
    /// Text runs for the host to rasterize with CoreText.
    pub fn text_runs(&self) -> &[TextRun] {
        &self.text_runs
    }
    /// Serialize text runs as JSON for the Swift host.
    pub fn text_runs_json(&self) -> String {
        let mut out = String::from("[");
        for (i, r) in self.text_runs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let clip = match r.clip {
                Some(c) => format!(
                    "[{},{},{},{},{}]",
                    c.rect.x, c.rect.y, c.rect.width, c.rect.height, c.radius
                ),
                None => "null".to_string(),
            };
            // `transform: rotate()` on the run or an ancestor: the host shapes
            // the text, so it turns the line itself.
            let rot = match r.rotation {
                Some(turn) => format!("[{},{},{}]", turn.angle, turn.cx, turn.cy),
                None => "null".to_string(),
            };
            out.push_str(&format!(
                "{{\"x\":{},\"y\":{},\"size\":{},\"family\":{},\"weight\":{},\"italic\":{},\"r\":{},\"g\":{},\"b\":{},\"ls\":{},\"ws\":{},\"text\":{},\"clip\":{},\"rot\":{}}}",
                r.x, r.baseline_y, r.font_size, json_escape(&r.font.family), r.font.weight,
                r.font.italic, r.color.0, r.color.1, r.color.2,
                r.letter_spacing, r.word_spacing,
                json_escape(&r.text), clip, rot
            ));
        }
        out.push(']');
        out
    }
}

/// An interactive page with a live DOM and JS runtime.
/// The device-pixel region a mutation frame has to repaint, or `None` when the
/// two lists are identical.
///
/// Only the items that differ count, old bounds and new: a box that moved has to
/// erase where it was. Repainting the whole list clipped to this region then
/// reproduces every pixel inside it — paint order is preserved and the region
/// starts from the background, so an op that overlaps a changed box is replayed
/// exactly as a full frame would replay it, and an unchanged op that comes
/// after a changed one costs nothing because it stays outside the region.
fn changed_region(
    previous: &DisplayList,
    previous_keys: &[u64],
    current: &DisplayList,
    current_keys: &[u64],
    scale: f32,
    width: usize,
    height: usize,
) -> Option<Rect> {
    let mut union: Option<Rect> = None;
    let (mut i, mut j) = (0usize, 0usize);
    while i < previous.items.len() || j < current.items.len() {
        match (previous.items.get(i), current.items.get(j)) {
            (Some(a), Some(b)) if same_op(a, key_at(previous_keys, i), b, key_at(current_keys, j)) => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) => {
                // An item present on one side only shifts every later index, so
                // a plain item-by-item walk would call the whole rest of the
                // document changed. If the two tails line up after skipping a
                // few items on exactly one side, only the skipped ones are new
                // or gone.
                if let Some((ni, nj)) = resync(
                    previous,
                    previous_keys,
                    i,
                    current,
                    current_keys,
                    j,
                ) {
                    for item in &previous.items[i..ni] {
                        union = grow(union, paint_bounds(&item.paint));
                    }
                    for item in &current.items[j..nj] {
                        union = grow(union, paint_bounds(&item.paint));
                    }
                    i = ni;
                    j = nj;
                } else {
                    // A replaced op (or an edit too tangled to realign): both
                    // versions are repainted.
                    union = grow(union, paint_bounds(&a.paint));
                    union = grow(union, paint_bounds(&b.paint));
                    i += 1;
                    j += 1;
                }
            }
            (Some(a), None) => {
                union = grow(union, paint_bounds(&a.paint));
                i += 1;
            }
            (None, Some(b)) => {
                union = grow(union, paint_bounds(&b.paint));
                j += 1;
            }
            (None, None) => break,
        }
    }
    let region = union?;
    // A rounded corner and a blurred shadow are coverage, so the pixel just
    // outside the box belongs to it: two device pixels of margin, clamped.
    let x0 = (region.x * scale - 2.0).max(0.0);
    let y0 = (region.y * scale - 2.0).max(0.0);
    let x1 = ((region.x + region.width) * scale + 2.0).min(width as f32);
    let y1 = ((region.y + region.height) * scale + 2.0).min(height as f32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// Where the two lists line up again after one contiguous insertion or removal.
///
/// Accepted only when everything past that point is identical, so the guess can
/// never hide a changed op: the common frame (a box appeared or went away and
/// nothing else moved) realigns, anything more tangled does not and falls back
/// to repainting both versions item by item.
fn resync(
    previous: &DisplayList,
    previous_keys: &[u64],
    i: usize,
    current: &DisplayList,
    current_keys: &[u64],
    j: usize,
) -> Option<(usize, usize)> {
    /// A longer insertion than this is not worth realigning: it is not the
    /// "one box appeared" shape a frame usually has.
    const MAX_SKIP: usize = 4;
    for skip in 1..=MAX_SKIP {
        if tails_match(previous, previous_keys, i, current, current_keys, j + skip) {
            return Some((i, j + skip));
        }
        if tails_match(previous, previous_keys, i + skip, current, current_keys, j) {
            return Some((i + skip, j));
        }
    }
    None
}

/// Whether both lists hold the same ops from these indices to their end.
fn tails_match(
    previous: &DisplayList,
    previous_keys: &[u64],
    i: usize,
    current: &DisplayList,
    current_keys: &[u64],
    j: usize,
) -> bool {
    let (left, right) = (&previous.items, &current.items);
    i <= left.len()
        && j <= right.len()
        && left.len() - i == right.len() - j
        && (i..left.len()).zip(j..right.len()).all(|(a, b)| {
            same_op(
                &left[a],
                key_at(previous_keys, a),
                &right[b],
                key_at(current_keys, b),
            )
        })
}

/// The pixel identity of an op, when the op carries pixels of its own.
///
/// Two images are the same picture when they come from the same decoded source
/// at the same size and byte length; comparing the bytes themselves would walk
/// every pixel of every image on every frame, which is what a diff must not do.
/// An image re-fetched under the same source, size and length would go
/// unnoticed — inline SVG and data URLs are keyed by their own markup, so they
/// cannot hit that case.
pub(super) fn image_key(src: &str, width: u32, height: u32, len: usize) -> u64 {
    // FNV-1a over the source, then the shape: both cheap and stable per frame.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in src.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ u64::from(width).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ u64::from(height).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ u64::try_from(len).unwrap_or(u64::MAX)
}

/// Whether two ops paint the same pixels.
///
/// Images are compared by their key and their geometry instead of their bytes;
/// every other op is plain data and compares directly.
fn same_op(
    a: &swiftforge_display::DisplayItem,
    a_key: u64,
    b: &swiftforge_display::DisplayItem,
    b_key: u64,
) -> bool {
    use swiftforge_display::Paint;
    match (&a.paint, &b.paint) {
        (
            Paint::Image {
                rect: ra,
                img_width: wa,
                img_height: ha,
                ..
            },
            Paint::Image {
                rect: rb,
                img_width: wb,
                img_height: hb,
                ..
            },
        ) => {
            a.node == b.node
                && a.clip == b.clip
                && ra == rb
                && wa == wb
                && ha == hb
                && a_key == b_key
        }
        _ => a == b,
    }
}

/// The key of the item at `index`, with `0` for ops that carry none.
fn key_at(keys: &[u64], index: usize) -> u64 {
    keys.get(index).copied().unwrap_or(0)
}

/// The smallest rect containing both, for the union above.
fn grow(union: Option<Rect>, r: Rect) -> Option<Rect> {
    Some(match union {
        None => r,
        Some(u) => {
            let x = u.x.min(r.x);
            let y = u.y.min(r.y);
            let x1 = (u.x + u.width).max(r.x + r.width);
            let y1 = (u.y + u.height).max(r.y + r.height);
            Rect {
                x,
                y,
                width: x1 - x,
                height: y1 - y,
            }
        }
    })
}

/// The area a paint op can touch, in CSS pixels.
fn paint_bounds(paint: &swiftforge_display::Paint) -> Rect {
    use swiftforge_display::Paint;
    match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::Image { rect, .. } => *rect,
        Paint::BoxShadow {
            rect,
            dx,
            dy,
            blur,
            spread,
            inset,
            ..
        } => {
            // An inset shadow is cast inwards and stays inside the box; an outer
            // one reaches past it by its blur, its spread and its offset.
            if *inset {
                return *rect;
            }
            let reach = blur.abs() + spread.abs();
            Rect {
                x: rect.x - reach - dx.abs(),
                y: rect.y - reach - dy.abs(),
                width: rect.width + 2.0 * (reach + dx.abs()),
                height: rect.height + 2.0 * (reach + dy.abs()),
            }
        }
        // The canvas carries no text (the host shapes it), but a run that
        // changed still widens the region, so the host redraws over fresh pixels.
        Paint::TextRun {
            x,
            baseline_y,
            font_size,
            text,
            ..
        } => {
            let width = font_size * text.chars().count() as f32;
            Rect {
                x: *x,
                y: baseline_y - font_size,
                width: width.max(*font_size),
                height: font_size * 2.0,
            }
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
