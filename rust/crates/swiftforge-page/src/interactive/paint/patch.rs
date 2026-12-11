//! The end of a frame: repaint only the damage the display-list diff found onto
//! the previous pixels, or paint the whole canvas, and report the stages.

use swiftforge_render::paint_tiles;

use super::super::damage::changed_rects;
use super::super::*;
use super::layout::LayoutSplit;
use super::style::CascadeSplit;
use super::ms_since;

/// The device-pixel size of a frame and the scale it is painted at.
#[derive(Clone, Copy)]
pub(super) struct FrameSize {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) scale: f32,
}

impl FrameSize {
    /// The frame size for a page, at the scale it paints.
    pub(super) fn for_page(page: &InteractivePage) -> Self {
        let scale = page.device_scale;
        FrameSize {
            width: (page.viewport.width * scale).round() as usize,
            height: (page.viewport.height * scale).round() as usize,
            scale,
        }
    }
}

/// The five clock reads of one frame and the counters its stages reported.
pub(super) struct FrameClock {
    pub(super) marks: [std::time::Instant; 5],
    pub(super) cascade: CascadeSplit,
    pub(super) layout: LayoutSplit,
}

/// A frame that is the previous pixels plus a local change: what the diff
/// compares and what the patch repaints.
pub(super) struct Patch {
    pub(super) canvas: Canvas,
    /// The display list the previous pixels were rasterized from.
    pub(super) old: DisplayList,
    pub(super) old_keys: Vec<u64>,
    pub(super) list: DisplayList,
    pub(super) keys: Vec<u64>,
    pub(super) size: FrameSize,
}

impl InteractivePage {
    /// Repaint only the damaged regions onto the previous frame's pixels.
    pub(super) fn patch_frame(&mut self, clock: FrameClock, patch: Patch) -> &Canvas {
        let mut clock = clock;
        let Patch {
            canvas: mut canvas,
            old,
            old_keys,
            list,
            keys,
            size,
        } = patch;
        clock.marks[3] = std::time::Instant::now();
        self.frame_damage = changed_rects(&old, &old_keys, &list, &keys, size.scale, size.width, size.height);
        // No damage means the pixels did not move: the canvas is the previous
        // one, not a full repaint.
        self.frame_full = false;
        self.scroll_paint = None;
        if !self.frame_damage.is_empty() {
            for rect in &self.frame_damage {
                canvas.clear_rect(*rect);
            }
            canvas.set_damage(&self.frame_damage);
            self.refresh_text_runs(&list);
            // `paint_tiles` keeps the serial pixels: it only splits the work
            // above 8 192 device pixels of damage, and returns 0 when it did
            // not. A 42x22 damage band stays serial.
            let _ = paint_tiles(&mut canvas, &list);
            self.verify_damage(&canvas, &list, size);
        }
        self.display_list = Some(list);
        self.display_keys = keys;
        self.last_canvas = Some(canvas);
        self.last_canvas_scroll = 0.0;
        let raster = ms_since(clock.marks[3]);
        self.record_stages(&clock, raster);
        self.last_canvas.as_ref().unwrap()
    }

    /// Paint the whole canvas and report the stages.
    pub(super) fn full_frame(
        &mut self,
        clock: FrameClock,
        list: DisplayList,
        keys: Vec<u64>,
    ) -> &Canvas {
        let mut clock = clock;
        // A full render is not a scroll: the content may have changed anywhere,
        // so the next frame must not be built by shifting the previous one.
        self.frame_damage.clear();
        self.frame_full = true;
        self.scroll_paint = None;
        self.display_list = Some(list);
        self.display_keys = keys;
        self.last_canvas = None;
        clock.marks[3] = std::time::Instant::now();
        // `redraw` paints and leaves its own raster time in `frame_stages`; the
        // reference it returns would keep `self` borrowed for the assignment.
        self.redraw();
        let raster = self.frame_stages.raster;
        self.record_stages(&clock, raster);
        self.last_canvas.as_ref().unwrap()
    }

    /// Record the frame's stage counters and hand them to the page's budget.
    fn record_stages(&mut self, clock: &FrameClock, raster: f64) {
        let ms = |a: std::time::Instant, b: std::time::Instant| {
            b.duration_since(a).as_secs_f64() * 1000.0
        };
        self.frame_stages = FrameStages {
            cascade: ms(clock.marks[0], clock.marks[1]),
            cascade_candidates: clock.cascade.candidates,
            cascade_selector_tests: clock.cascade.selector_tests,
            cascade_match: clock.cascade.matching,
            cascade_apply: clock.cascade.applying,
            cascade_tag: clock.cascade.tag_defaults,
            cascade_inherit: clock.cascade.inheritance,
            cascade_custom: clock.cascade.custom_properties,
            cascade_css: clock.cascade.css,
            layout: ms(clock.marks[1], clock.marks[2]),
            layout_images: clock.layout.images,
            layout_tree: clock.layout.tree,
            layout_svg: clock.layout.svg,
            layout_copy: clock.layout.copy,
            display: ms(clock.marks[2], clock.marks[3]),
            raster,
        };
        let stages = self.frame_stages;
        self.add_frame_stages(stages);
    }

    /// Repaint the same display list whole and name what the patch got wrong.
    ///
    /// A short damage rect is a stale rectangle nobody sees until a scroll, so
    /// the check has to run where a wrong rect is cheap to fix: a debug build,
    /// on request, per frame.
    fn verify_damage(&mut self, patched: &Canvas, list: &DisplayList, size: FrameSize) {
        self.frame_damage_error = None;
        if !swiftforge_render::verify_requested() {
            return;
        }
        let mut full = match self.canvas_background {
            Some(bg) => Canvas::new_scaled_with_background(size.width, size.height, size.scale, bg),
            None => Canvas::new_scaled(size.width, size.height, size.scale),
        };
        let _ = paint_tiles(&mut full, list);
        if let Some(rect) = swiftforge_render::first_mismatch(patched, &full) {
            self.frame_damage_error = Some(format!(
                "damage verifier: a {}x{} rect at ({}, {}) differs from a full repaint",
                rect.width as usize, rect.height as usize, rect.x as i32, rect.y as i32
            ));
        }
    }
}
