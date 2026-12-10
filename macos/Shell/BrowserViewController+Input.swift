// BrowserViewController+Input.swift — clicks, the pointer, the wheel and keys
// over the page surface.
//
// Split out of `BrowserViewController.swift` so that file stays under the
// 1000-line limit (`AGENTS.md` rule 6). The behaviour is unchanged.

import AppKit

extension BrowserViewController {
    // MARK: - Input

    @objc func contentClicked(_ gr: NSClickGestureRecognizer) {
        // ⌘-click opens a link beside the page instead of following it here.
        let newTab = NSApp.currentEvent?.modifierFlags.contains(.command) ?? false
        clickPage(at: gr.location(in: contentView), newTab: newTab)
    }

    @objc func contentMiddleClicked(_ gr: NSClickGestureRecognizer) {
        clickPage(at: gr.location(in: contentView), newTab: true)
    }

    /// Click the page at a view point; with `newTab`, a link there opens in a
    /// fresh tab and the page stays where it was. A load owns the engine thread,
    /// so hit-testing waits for it by being ignored.
    func clickPage(at viewPoint: NSPoint, newTab: Bool) {
        guard !loading, let page else { return }
        view.window?.makeFirstResponder(contentView)
        // The surface is unflipped (bottom-left origin) while the engine takes
        // points top-down in CSS pixels; the conversion lives in ShellGeometry.
        let p = ShellGeometry.enginePoint(
            viewPoint: viewPoint,
            surface: contentView.bounds.size
        )
        if newTab {
            // Resolve the link without following it, so a link inside an
            // isolated frame opens beside the page instead of loading there.
            guard let link = page.newTabClick(x: Float(p.x), y: Float(p.y)) else { return }
            openInNewTab(link)
        } else {
            follow(linkAtX: Float(p.x), y: Float(p.y))
        }
    }

    /// Hands a pointer position to the engine so `:hover` rules follow it; during
    /// a load it waits in `pendingPointer`.
    func handleMouseMove(_ p: NSPoint) {
        guard !loading else {
            pendingPointer = p
            return
        }
        movePointer(to: p)
    }

    func movePointer(to p: NSPoint) {
        guard let page else { return }
        let q = ShellGeometry.enginePoint(viewPoint: p, surface: contentView.bounds.size)
        // The line names the link under the pointer, as a browser's does; the
        // page state comes back when the pointer leaves it.
        let pointer = page.pointer(x: Float(q.x), y: Float(q.y))
        if pointer.link?.url != hoverURL {
            hoverURL = pointer.link?.url
            refreshStatus()
        }
        if pointer.changed {
            presentCurrentFrame()
        }
    }

    /// The pointer left the page: no link is under it any more.
    func pointerExited() {
        guard hoverURL != nil else { return }
        hoverURL = nil
        refreshStatus()
    }

    /// Follows a link when the click landed on one; otherwise shows whatever the
    /// page's own click handlers changed.
    func follow(linkAtX x: Float, y: Float) {
        guard let page else { return }
        guard let navigation = page.click(x: x, y: y) else {
            // A click may move focus (`:focus`, `:focus-within`) or change the
            // DOM, so the page is restyled, not just re-blitted.
            renderCurrentPage()
            updateStatus()
            return
        }
        if navigation.opensInNewTab {
            openInNewTab(navigation)
        } else {
            load(navigation.url, referrerPolicy: navigation.referrerPolicy)
        }
    }

    /// Open a link in a fresh, active tab, keeping the referrer policy it named.
    func openInNewTab(_ navigation: Page.ClickNavigation) {
        addTab(
            loading: navigation.url,
            referrerPolicy: navigation.referrerPolicy,
            at: tabs.count
        )
    }

    func handleScroll(_ event: NSEvent) {
        // Trackpads report pixel deltas; a classic wheel reports line counts
        // (±1 per notch), which would otherwise move the page by one pixel.
        let deltaY = ShellGeometry.scrollDelta(
            hasPreciseDeltas: event.hasPreciseScrollingDeltas,
            deltaY: event.scrollingDeltaY
        )
        scroll(by: deltaY, at: contentView.convert(event.locationInWindow, from: nil))
    }

    /// Accumulate the wheel delta into the engine scroll offset and present the
    /// new frame; during a load the step waits in `pendingWheel`.
    /// `scrollingDeltaY` is negative when scrolling down (revealing lower
    /// content), so we subtract it to increase the offset.
    func scroll(by deltaY: CGFloat, at viewPoint: NSPoint) {
        guard let page else { return }
        guard !loading else {
            pendingWheel = (dy: (pendingWheel?.dy ?? 0) + deltaY, point: viewPoint)
            refreshStatus()
            return
        }
        // A wheel over an isolated cross-site frame scrolls that frame's own
        // document (ADR 0010); only the rest of the surface scrolls the page.
        // The surface is unflipped, so flip y the way hit-testing does.
        let p = ShellGeometry.enginePoint(viewPoint: viewPoint, surface: contentView.bounds.size)
        if page.scrollChild(x: Float(p.x), y: Float(p.y), dy: -Float(deltaY)) {
            lastScrollAt = Date()
            presentCurrentFrame()
            // The accessible frames move with the content, not with the document.
            presentAccessibilityAtCurrentScroll()
            return
        }
        // Engine-side scroll only re-rasterizes its cached layout (~1.5 ms), so
        // no full pipeline run is needed here.
        let next = ShellGeometry.clampedScroll(
            CGFloat(page.scrollY) - deltaY,
            contentHeight: CGFloat(page.contentHeight),
            viewportHeight: contentView.bounds.height
        )
        page.setScroll(Float(next))
        lastScrollAt = Date()
        presentCurrentFrame()
        // What a screen reader reads has to follow the page it reads.
        presentAccessibilityAtCurrentScroll()
    }
}
