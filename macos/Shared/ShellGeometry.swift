// ShellGeometry.swift — the pure coordinate and scroll arithmetic of the shell.
//
// AppKit reports pointer positions from the bottom-left of an unflipped view;
// the engine takes points from the top-left. Every conversion lives here so it
// is exercised by the unit tests instead of being copied into three handlers.

import CoreGraphics

enum ShellGeometry {
    /// A point in view coordinates (bottom-left origin) as an engine point
    /// (top-left origin). The engine's viewport is in CSS pixels, which are
    /// points here — the raster may be 2x, but hit testing is not.
    static func enginePoint(viewPoint p: CGPoint, surface: CGSize) -> CGPoint {
        guard surface.width > 0, surface.height > 0 else { return .zero }
        return CGPoint(x: p.x, y: surface.height - p.y)
    }

    /// A scroll offset kept inside the document's scrollable range.
    static func clampedScroll(
        _ y: CGFloat,
        contentHeight: CGFloat,
        viewportHeight: CGFloat
    ) -> CGFloat {
        let maxScroll = max(0, contentHeight - viewportHeight)
        return min(max(0, y), maxScroll)
    }

    /// One scroll event's vertical delta in pixels.
    ///
    /// A trackpad reports pixel deltas; a classic wheel reports line counts
    /// (±1 per notch), which would otherwise move the page by one pixel.
    static func scrollDelta(hasPreciseDeltas: Bool, deltaY: CGFloat) -> CGFloat {
        hasPreciseDeltas ? deltaY : deltaY * 24
    }

    /// A usable backing-scale factor: `NSScreen` reports 0 for a window that is
    /// not on a display yet, and the engine rasterizes at 1..3 pixels per CSS
    /// pixel.
    static func clampedScale(_ scale: CGFloat) -> CGFloat {
        guard scale.isFinite, scale >= 1 else { return 1 }
        return min(scale, 3)
    }
}
