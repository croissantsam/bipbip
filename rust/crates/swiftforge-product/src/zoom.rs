//! Page zoom, the way a browser does it: the CSS viewport shrinks by the zoom
//! factor, so the page lays out at the smaller width instead of being scaled as
//! pixels. Text stays sharp, and a media query sees the zoomed width — which is
//! what `matchMedia` and `innerWidth` report at 200 % in Chrome.
//!
//! The host scales the raster it draws by the same factor. The engine keeps the
//! factor and the unzoomed viewport, so `2x` then `1x` returns to where it was.

use swiftforge_page::{InteractivePage, Viewport};

/// The zoom levels a page may take. Outside this range the page stops being
/// usable, so a request is clamped rather than honoured.
pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 5.0;

/// A page's zoom state: the viewport its shell gave it, and the factor the page
/// is laid out at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    base: Viewport,
    factor: f32,
}

impl Zoom {
    /// Start at 100 % of the page's current viewport.
    pub fn new(page: &InteractivePage) -> Self {
        Zoom {
            base: page.viewport(),
            factor: 1.0,
        }
    }

    /// The zoom factor, 1.0 = 100 %.
    pub fn factor(&self) -> f32 {
        self.factor
    }

    /// The viewport the shell gave the page, before zoom.
    pub fn base_viewport(&self) -> Viewport {
        self.base
    }

    /// The viewport the page should use at `factor`, without applying it.
    pub fn viewport_for(&self, factor: f32) -> Viewport {
        let factor = factor.clamp(MIN_ZOOM, MAX_ZOOM);
        Viewport {
            width: (self.base.width / factor).round().max(1.0),
            height: (self.base.height / factor).round().max(1.0),
        }
    }

    /// Zoom the page to `factor` and return the viewport it now lays out at.
    /// The caller draws the next frame scaled by this factor; nothing is
    /// rendered here.
    pub fn set(&mut self, page: &mut InteractivePage, factor: f32) -> Viewport {
        self.factor = factor.clamp(MIN_ZOOM, MAX_ZOOM);
        let viewport = self.viewport_for(self.factor);
        page.set_viewport(viewport);
        viewport
    }

    /// Zoom by a number of steps, as `⌘+` and `⌘-` do, clamped to the range.
    pub fn step(&mut self, page: &mut InteractivePage, steps: i32) -> Viewport {
        let factor = if steps == 0 {
            self.factor
        } else {
            let step = 1.1_f32;
            if steps > 0 {
                self.factor * step.powi(steps)
            } else {
                self.factor / step.powi(-steps)
            }
        };
        self.set(page, factor)
    }
}
