// AccessibilityGeometry.swift — where an engine rectangle lands in the page view.
//
// The engine reports CSS pixels in document space, with y growing downwards. The
// page view is unflipped and shows the scrolled document, so a rectangle is
// flipped and moved by the page's scroll offset. This arithmetic is here, free
// of AppKit, because a reader that scrolls reads frames from it: one wrong flip
// puts every element on the wrong half of the window, and a stale offset puts
// them all above or below where they are.

import CoreGraphics

enum AccessibilityGeometry {
    /// A node's box in the page view's coordinates.
    ///
    /// `scrollY` is the page's vertical offset in CSS pixels, so a node above
    /// the visible part gets a box below the view's bottom edge — off screen,
    /// which is where it is.
    static func parentRect(of frame: CGRect, scrollY: CGFloat, viewHeight: CGFloat) -> CGRect {
        let top = frame.minY - scrollY
        return CGRect(
            x: frame.minX,
            y: viewHeight - top - frame.height,
            width: frame.width,
            height: frame.height
        )
    }
}
