//! Painting: style, layout, display list and pixels, the damage rectangle a
//! mutation costs, and the accelerated scroll path.
//!
//! [`render`](InteractivePage::render) is an orchestrator: one child module per
//! stage it runs — `frame` (the frame boundary and its animation frame),
//! `style` (the stylesheet and the cascade), `layout` (geometry and the
//! scroll-container copy), `display` (the display list) and `patch` (the
//! damaged repaint and the stage counters it reports).

use swiftforge_display::DisplayList;
use swiftforge_display::Rect;
use swiftforge_layout::LayoutBox;
use swiftforge_render::collect_text_runs_in_viewport;
use swiftforge_render::paint_tiles;
use swiftforge_render::Canvas;
use swiftforge_render::TextRun;

use super::*;

mod display;
mod frame;
mod layout;
mod patch;
mod style;

use frame::FrameMemory;
use patch::FrameClock;
use patch::FrameSize;
use patch::Patch;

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
    /// The device-pixel regions the last render actually repainted.
    ///
    /// Empty means the frame took the full path (first frame, resize, zoom, a
    /// scrolled document) or that nothing changed at all. Anything else is the
    /// regions the display-list diff narrowed the work to, once the canvas
    /// clipped them. Read [`last_frame_is_full`](Self::last_frame_is_full) first:
    /// a frame can report no region because its pixels did not move, or because
    /// it repainted everything, and only the first may be patched.
    ///
    /// A list, not one union: a caret at the top and a clock at the bottom are
    /// two small regions, and the band between them is untouched pixels (ADR
    /// 0055 D2).
    pub fn last_damage(&self) -> &[Rect] {
        &self.frame_damage
    }
    /// What the damage verifier found wrong in the last patch, if it ran.
    ///
    /// Only a debug build with `SF_VERIFY_DAMAGE=1` fills this in: the verifier
    /// repaints the frame whole and compares it with the patched one, which is
    /// the cost damage tracking exists to remove (ADR 0055, D7).
    pub fn last_damage_error(&self) -> Option<&str> {
        self.frame_damage_error.as_deref()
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

    /// What the last scroll frame repainted: the paint ops whose bounds
    /// overlapped a repainted region, and those device-pixel regions.
    ///
    /// `None` when the last frame was not a scroll frame. A scroll frame always
    /// reports `last_frame_is_full() == true`, because the host cannot patch a
    /// band of a frame whose rows moved; this is the engine's own cost account,
    /// not a region a host may patch.
    pub fn last_scroll_paint(&self) -> Option<(usize, &[Rect])> {
        self.scroll_paint
            .as_ref()
            .map(|(items, rects)| (*items, rects.as_slice()))
    }
    /// Recompute styles, layout, display list and pixels from the current DOM.
    pub fn render(&mut self) -> &Canvas {
        let mut marks = [std::time::Instant::now(); 5];
        let memory = self.begin_frame();
        let styled = self.cascade_frame();
        marks[1] = std::time::Instant::now();
        let mut laid = self.layout_frame(&styled.cache);
        // The frame has the styles it needs; hand the cache back to the page so
        // the next frame can reuse them.
        self.style_cache = styled.cache;
        marks[2] = std::time::Instant::now();
        // The selected range is a `::selection` property of the boxes it covers:
        // mark the tree the list is built from, before it is borrowed.
        // A modal dialog goes over the page, and the page under it is inert;
        // both are properties of the tree the list and hit tests are built from.
        self.apply_modal(laid.painted_mut());
        self.apply_popover(laid.painted_mut());
        self.apply_selection(laid.painted_mut());
        let painted = laid.painted();
        // Observers take their geometry from this frame and no other, and the
        // nested documents are laid out before the list composites them.
        let (list, keys) = self.display_frame(&laid.root, painted);
        // The frame is built: keep the tree it painted so a hit test reads what
        // is on screen (`hit_root`), not the unscrolled geometry.
        self.painted_layout = laid.scrolled;
        self.display_items = list.items.len();
        // Full content height drives the host scroll range; never smaller than
        // the viewport (so there is nothing to scroll when content fits).
        self.content_height = list.content_bottom().max(self.viewport.height);
        // Keep the laid-out list around: scrolling only translates it, so it
        // can be re-rasterized without re-parsing CSS, re-running the cascade
        // or re-laying out (where nearly all of a real page's render time goes).
        self.list_viewport = (self.viewport.width as usize, self.viewport.height as usize);
        self.list_scroll = 0.0;
        self.sheet_cache = Some((styled.css, styled.sheet));
        self.scroll_pending = 0.0;
        let size = FrameSize::for_page(self);
        let clock = FrameClock {
            marks,
            cascade: styled.split,
            layout: laid.split,
        };
        if let Some((canvas, old_keys, old)) = self.previous_pixels(memory, size) {
            let patch = Patch {
                canvas,
                old,
                old_keys,
                list,
                keys,
                size,
            };
            return self.patch_frame(clock, patch);
        }
        self.full_frame(clock, list, keys)
    }

    /// The previous pixels and the list they were rasterized from, when this
    /// frame is that one plus a local change.
    ///
    /// Anything else — a first frame, a resize, a zoom, a scrolled document —
    /// keeps the full repaint, so its answer is `None`. The canvas can only be
    /// patched at the size and scale it was painted for.
    fn previous_pixels(
        &self,
        memory: FrameMemory,
        size: FrameSize,
    ) -> Option<(Canvas, Vec<u64>, DisplayList)> {
        if self.scroll_y != 0.0 || self.last_canvas_scroll != 0.0 {
            return None;
        }
        let canvas = memory.canvas?;
        let old = memory.list?;
        if canvas.width != size.width || canvas.height != size.height || canvas.scale != size.scale {
            return None;
        }
        Some((canvas, memory.keys, old))
    }

    /// The text runs the host shapes for `list`, in device pixels.
    pub(super) fn refresh_text_runs(&mut self, list: &DisplayList) {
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
                    clip.corners = clip.corners.scaled(scale);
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
            self.frame_damage.clear();
            self.frame_full = false;
            self.scroll_paint = None;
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
        // fixed box is anchored to it: their pixels must not move with the
        // copy. They are layers: the content is shifted by copy, and only the
        // anchored ranges are repainted where they sit (and wherever their old
        // pixels landed, which is one `rows`-tall strip on one side).
        let damage = if reusable && rows == 0 {
            // Less than half a device pixel of travel: nothing to paint, the
            // frame stays as it is and the offset waits for the next event.
            self.display_list = Some(list);
            self.frame_damage.clear();
            self.frame_full = false;
            self.scroll_paint = None;
            return self.last_canvas.as_ref().unwrap();
        } else if reusable && rows < h {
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
        let mut repainted: Vec<Rect> = Vec::new();
        if let (Some(rows), Some(previous)) = (damage, self.last_canvas.take()) {
            // `step` is how far the content rises (positive when the page
            // scrolls down); the copy takes the opposite sign. The copy and the
            // list move by the same whole number of device pixels, so the copy
            // leaves exactly `rows` blank rows — no margin. The revealed strip
            // is at the bottom when the content rises, at the top when it falls.
            canvas.copy_scrolled(&previous, -step);
            let band_y = if step > 0 { (h - rows) as f32 } else { 0.0 };
            repainted.push(Rect {
                x: 0.0,
                y: band_y,
                width: w as f32,
                height: rows as f32,
            });
            // An anchored layer did not move, so the copy left its pixels one
            // `rows`-tall strip away from where they belong: repaint the layer
            // and the strip its old pixels landed in. Everything under the
            // layer is in that region too, so the op covering it runs in the
            // same pass.
            for layer in list.anchored_layers() {
                let x0 = (layer.rect.x * scale).floor().max(0.0);
                let x1 = ((layer.rect.x + layer.rect.width) * scale)
                    .ceil()
                    .min(w as f32);
                let top = (layer.rect.y * scale).floor();
                let bottom = ((layer.rect.y + layer.rect.height) * scale).ceil();
                let (y0, y1) = if step > 0 {
                    (top - rows as f32, bottom)
                } else {
                    (top, bottom + rows as f32)
                };
                let y0 = y0.max(0.0);
                let y1 = y1.min(h as f32);
                if x1 > x0 && y1 > y0 {
                    repainted.push(Rect {
                        x: x0,
                        y: y0,
                        width: x1 - x0,
                        height: y1 - y0,
                    });
                }
            }
            for rect in &repainted {
                canvas.clear_rect(*rect);
            }
            canvas.set_damage(&repainted);
        }
        let _workers = paint_tiles(&mut canvas, &list);
        // What this frame actually painted, for a test or a report: the ops
        // whose bounds overlap a repainted region. A copied scroll frame with
        // no anchored box paints none of the content.
        let painted_items = match damage {
            Some(_) => list
                .items
                .iter()
                .filter(|item| {
                    let b = swiftforge_display::item_rect(item);
                    repainted.iter().any(|r| {
                        b.x < r.x + r.width
                            && b.x + b.width > r.x
                            && b.y < r.y + r.height
                            && b.y + b.height > r.y
                    })
                })
                .count(),
            None => list.items.len(),
        };
        self.scroll_paint = damage.map(|_| (painted_items, repainted.clone()));
        self.display_list = Some(list);
        self.last_canvas = Some(canvas);
        // A scroll built a new canvas from the previous one: a host holding the
        // old pixels cannot patch the band alone, because everything above or
        // below it moved. It is a full frame to any host.
        self.frame_damage.clear();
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
    pub(super) fn publish_layout_snapshot(&self, revision: u64) {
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
    /// Whether an `EventSource` holds an event the page has not seen.
    ///
    /// A host that draws on its own schedule (a renderer behind a pipe) asks
    /// this to know that the page owes a frame even though nothing moves.
    pub fn pending_event_source(&self) -> bool {
        self.ctx.pending_event_source()
    }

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
                    c.rect.x, c.rect.y, c.rect.width, c.rect.height, c.corners.max()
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
