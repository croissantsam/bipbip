// BrowserViewController+Frames.swift — presenting a frame without waiting.
//
// A frame is not a copy: it runs the page, and one Speedometer test step is
// seconds of script. The main thread therefore never asks the engine for a frame
// and waits for it; the engine job paints and copies, and the completion here
// patches the surface (ADR 0059).
//
// Split out of `BrowserViewController.swift` so that file stays under the size
// limit. The behaviour is the same frame, one thread further along.

import AppKit

extension BrowserViewController {
    /// Ask the engine for the page's frame, sized to the current viewport.
    ///
    /// The work runs on the engine thread; the main thread only leaves the
    /// question. Style + layout dominate a render (~35 ms on a real page), so the
    /// viewport is re-applied only when it changed — and that job copies the
    /// frame whole, because a surface of a new size cannot be patched.
    func renderCurrentPage(paint: Bool = true) {
        guard page != nil, !loading else { return }
        let size = contentView.bounds.size
        // The viewport is in points (CSS pixels); the scale tells the engine to
        // rasterize the frame at the display's resolution. A window dragged to
        // another display changes the scale, so it is part of the cache key.
        let scale = ShellGeometry.clampedScale(
            contentView.window?.backingScaleFactor
                ?? NSScreen.main?.backingScaleFactor
                ?? 1
        )
        var viewport: (width: UInt32, height: UInt32, scale: Float)?
        if size != lastViewportSize || scale != lastScale {
            lastViewportSize = size
            lastScale = scale
            viewport = (
                max(1, UInt32(size.width)),
                max(1, UInt32(size.height)),
                Float(scale)
            )
        }
        presentCurrentFrame(paint: paint, whole: viewport != nil, viewport: viewport)
    }

    /// Show the page's current frame.
    ///
    /// One frame job at most: input that arrives while one runs marks a repaint
    /// for when it lands, and a frame from a page that is no longer on screen is
    /// dropped. Nothing here waits for the engine (ADR 0059).
    func presentCurrentFrame(
        paint: Bool = true,
        whole: Bool = false,
        viewport: (width: UInt32, height: UInt32, scale: Float)? = nil
    ) {
        guard let page, !loading else { return }
        if frameInFlight {
            frameRequested = true
            frameWhole = frameWhole || whole
            return
        }
        frameInFlight = true
        let generation = frameGeneration
        page.frameAsync(paint: paint, whole: whole, viewport: viewport) { [weak self] frame in
            guard let self else { return }
            self.frameInFlight = false
            let current = generation == self.frameGeneration && !self.loading
            if current, let frame {
                if self.contentView.apply(frame) {
                    self.framesPresented += 1
                    // The input method's candidate window points at the caret
                    // this frame painted.
                    self.contentView.imeCaretRect = frame.caretRect
                    self.writeDump(frame)
                    // The video boxes are the platform player's to paint, and the
                    // snapshot travelled with the frame (ADR 0066).
                    self.contentView.presentMedia(MediaElement.parse(frame.mediaJSON), title: frame.title)
                    if self.contentView.onMediaCommand == nil {
                        // The Mac's media keys and the Now Playing panel go to
                        // the page too, so its element stays the source of truth.
                        self.contentView.onMediaCommand = { [weak self] node, command, value in
                            _ = self?.page?.mediaCommand(node: node, command: command, value: value)
                        }
                        // A page that captures a video or draws it into a
                        // canvas reads the picture on screen, and the player
                        // lends it (ADR 0077).
                        self.contentView.onMediaDemands = { [weak self] done in
                            self?.page?.mediaDemands(done: done) ?? done([])
                        }
                        self.contentView.onMediaPicture = { [weak self] node, width, height, rgba, done in
                            self?.page?.mediaPicture(
                                node: node,
                                width: width,
                                height: height,
                                rgba: rgba,
                                done: done
                            )
                        }
                    }
                } else if !whole {
                    // The view holds no frame of this size yet: copy one whole.
                    self.frameWhole = true
                    self.frameRequested = true
                }
                // The title travels with the frame, so showing it costs no
                // second engine call the main thread would wait for.
                self.refreshTitle(frame.title)
            }
            if self.frameRequested {
                let againWhole = self.frameWhole
                self.frameRequested = false
                self.frameWhole = false
                self.presentCurrentFrame(whole: againWhole)
            }
        }
    }

    /// Keep the caption — window and tab strip — on the document's title.
    ///
    /// The title comes with the frame: a page can retitle itself at any time (a
    /// client-side router does it on every navigation), and reading it here would
    /// be a second engine call the main thread would wait for.
    func refreshTitle(_ title: String) {
        guard let tab = activeTab else { return }
        let changed = tab.title != title
        tab.title = title
        let caption = tab.caption
        if caption != currentTitle {
            currentTitle = caption
            view.window?.title = caption
        }
        if changed {
            syncTabs()
        }
    }

    /// Put the active tab's remembered title on the window now, without asking
    /// the engine: a tab switch must not wait for that tab's next frame.
    func refreshTitleFromTab() {
        guard let tab = activeTab else { return }
        let caption = tab.caption
        if caption != currentTitle {
            currentTitle = caption
            view.window?.title = caption
        }
        // Every tab's label comes from its title, so the strip follows a load
        // even when the tab it belongs to is not the one on screen.
        syncTabs()
    }

    /// `SF_DUMP`: write what this frame holds to `/tmp/sf_dump.txt`, from the
    /// frame itself instead of a second set of engine reads.
    func writeDump(_ frame: EngineFrame) {
        guard ProcessInfo.processInfo.environment["SF_DUMP"] != nil,
              frame.displayItems >= 0
        else { return }
        let w = max(1, Int(lastViewportSize.width))
        let h = max(1, Int(lastViewportSize.height))
        let dump = "viewport=\(w)x\(h) display_items=\(frame.displayItems) "
            + "nodes=\(frame.nodeCount) title=\(frame.title)\n"
            + (frame.textRunsJSON ?? "")
        try? dump.write(
            to: URL(fileURLWithPath: "/tmp/sf_dump.txt"),
            atomically: true,
            encoding: .utf8
        )
    }
}
