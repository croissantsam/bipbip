// MediaGeometry.swift — where a media element's box lands in the view.
//
// The engine lays a `<video>` out in viewport pixels with y growing downwards;
// the page view is unflipped, and its width can differ from the frame's (a
// window at 2x, a frame scaled to the view). The shell's player must sit
// exactly on that box, so the arithmetic lives here, away from the layers, and
// a test can pin it without a window.

import CoreGraphics

enum MediaGeometry {
    /// The element's box in the view's coordinates: scaled by the frame's
    /// ratio, then flipped, because the view's y grows upwards and the
    /// engine's does not.
    static func viewBox(_ rect: CGRect, in bounds: CGRect, scale: CGFloat) -> CGRect {
        CGRect(
            x: rect.minX * scale,
            y: bounds.height - rect.maxY * scale,
            width: rect.width * scale,
            height: rect.height * scale
        )
    }
}
