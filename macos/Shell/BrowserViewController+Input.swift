// BrowserViewController+Input.swift — clicks, the pointer, the wheel and keys
// over the page surface.
//
// Split out of `BrowserViewController.swift` so that file stays under the
// size limit (`AGENTS.md` rule 6). The behaviour is unchanged.

import AppKit

extension BrowserViewController {
    // MARK: - Input

    @objc func contentClicked(_ gr: NSClickGestureRecognizer) {
        // ⌘-click opens a link beside the page instead of following it here;
        // a Shift+click extends the selection instead of placing a caret.
        let flags = NSApp.currentEvent?.modifierFlags ?? []
        clickPage(
            at: gr.location(in: contentView),
            newTab: flags.contains(.command),
            extend: flags.contains(.shift)
        )
    }

    @objc func contentMiddleClicked(_ gr: NSClickGestureRecognizer) {
        clickPage(at: gr.location(in: contentView), newTab: true)
    }

    /// A drag over the page selects text from where it started to the pointer.
    /// The engine keeps both points, so a backwards drag selects backwards and
    /// a typed key replaces the range.
    @objc func contentDraggedText(_ gr: NSPanGestureRecognizer) {
        guard !loading, let page else { return }
        let current = gr.location(in: contentView)
        let moved = gr.translation(in: contentView)
        // A click may jitter by a point or two. Only a real drag selects, so a
        // click still places the caret.
        guard abs(moved.x) >= 3 || abs(moved.y) >= 3 else { return }
        let start = NSPoint(x: current.x - moved.x, y: current.y - moved.y)
        let a = ShellGeometry.enginePoint(viewPoint: start, surface: contentView.bounds.size)
        let b = ShellGeometry.enginePoint(viewPoint: current, surface: contentView.bounds.size)
        page.selectAsync(
            x0: Float(a.x), y0: Float(a.y), x1: Float(b.x), y1: Float(b.y)
        ) { [weak self] took in
            guard let self, took else { return }
            self.presentCurrentFrame()
        }
    }

    /// Click the page at a view point; with `newTab`, a link there opens in a
    /// fresh tab and the page stays where it was. With `extend`, the click
    /// moves the selection's focus and keeps its anchor, as a Shift+click does;
    /// a click with nothing to extend falls back to a plain click. A load owns
    /// the engine thread, so hit-testing waits for it by being ignored.
    func clickPage(at viewPoint: NSPoint, newTab: Bool, extend: Bool = false) {
        guard !loading, let page else { return }
        view.window?.makeFirstResponder(contentView)
        // The surface is unflipped (bottom-left origin) while the engine takes
        // points top-down in CSS pixels; the conversion lives in ShellGeometry.
        let p = ShellGeometry.enginePoint(
            viewPoint: viewPoint,
            surface: contentView.bounds.size
        )
        if extend {
            page.extendSelectionAsync(x: Float(p.x), y: Float(p.y)) { [weak self] took in
                guard let self, !self.loading else { return }
                if took {
                    self.presentCurrentFrame()
                } else {
                    // No editable element held a selection: a plain click.
                    self.clickPage(at: viewPoint, newTab: newTab)
                }
            }
            return
        }
        if newTab {
            // Resolve the link without following it, so a link inside an
            // isolated frame opens beside the page instead of loading there.
            page.clickAsync(x: Float(p.x), y: Float(p.y), newTab: true) { [weak self] link in
                guard let self, !self.loading, let link else { return }
                self.openInNewTab(link)
            }
        } else {
            follow(linkAtX: Float(p.x), y: Float(p.y))
        }
    }

    /// Hands a pointer position to the engine so `:hover` rules follow it; during
    /// a load it waits in `pendingPointer`. The answer lands on the main thread,
    /// so a frame in flight does not freeze the pointer (ADR 0059).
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
        page.pointerAsync(x: Float(q.x), y: Float(q.y)) { [weak self] changed, link in
            guard let self else { return }
            self.applyPointer(changed: changed, link: link)
        }
    }

    /// Show what a pointer move produced. A hover the engine could not answer
    /// yet is not lost: the answer lands and updates the line here.
    func applyPointer(changed: Bool, link: Page.ClickNavigation?) {
        if link?.url != hoverURL {
            hoverURL = link?.url
            refreshStatus()
        }
        if changed {
            presentCurrentFrame()
        }
    }

    /// A pointer the shell kept during a load: it is queued on the engine thread
    /// like any other, so it lands after the load's first frame.
    func movePointerAfterLoad(to p: NSPoint) {
        movePointer(to: p)
    }

    /// The pointer left the page: no link is under it any more.
    func pointerExited() {
        guard hoverURL != nil else { return }
        hoverURL = nil
        refreshStatus()
    }

    /// Follows a link when the click landed on one; otherwise shows whatever the
    /// page's own click handlers changed.
    ///
    /// The click runs on the engine thread, so a handler that starts a long job
    /// does not freeze the window (ADR 0059). The reads below run before the
    /// frame is asked for, so they do not wait behind it.
    func follow(linkAtX x: Float, y: Float) {
        guard let page else { return }
        page.clickAsync(x: x, y: y, newTab: false) { [weak self] navigation in
            guard let self, !self.loading else { return }
            guard let navigation else {
                // A click may move focus (`:focus`, `:focus-within`) or change the
                // DOM, so the page is restyled, not just re-blitted.
                self.updateStatus()
                self.renderCurrentPage()
                return
            }
            if navigation.opensInNewTab {
                self.openInNewTab(navigation)
            } else {
                self.load(navigation.url, referrerPolicy: navigation.referrerPolicy)
            }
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
        let x = Float(p.x), y = Float(p.y)
        let viewportHeight = contentView.bounds.height
        // The offset and the frame are read and made on the engine thread: the
        // wheel must not wait behind a frame a page is running (ADR 0059).
        SFEngineThread.async { [weak self] in
            if page.scrollChild(x: x, y: y, dy: -Float(deltaY)) {
                DispatchQueue.main.async { self?.showScrolledFrame(scrollY: nil) }
                return
            }
            // Engine-side scroll only re-rasterizes its cached layout (~1.5 ms),
            // so no full pipeline run is needed here.
            let next = ShellGeometry.clampedScroll(
                CGFloat(page.scrollY) - deltaY,
                contentHeight: CGFloat(page.contentHeight),
                viewportHeight: viewportHeight
            )
            page.setScroll(Float(next))
            let scrollY = CGFloat(page.scrollY)
            DispatchQueue.main.async { self?.showScrolledFrame(scrollY: scrollY) }
        }
    }

    /// Present the frame a scroll produced, and move what a screen reader reads
    /// with it. `scrollY` is nil when an isolated frame took the wheel: only its
    /// own document moved.
    private func showScrolledFrame(scrollY: CGFloat?) {
        lastScrollAt = Date()
        presentCurrentFrame()
        if let scrollY {
            presentAccessibilityAtCurrentScroll(scrollY: scrollY)
        } else {
            presentAccessibilityAtCurrentScroll()
        }
    }
}
