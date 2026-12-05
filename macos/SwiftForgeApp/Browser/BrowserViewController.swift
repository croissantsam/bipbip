// BrowserViewController.swift — minimal browser shell UI.
//
// The UI layer owns no engine logic. It forwards commands to the engine and
// renders engine-reported state. Page content rendering arrives in M1+.

import AppKit

final class BrowserViewController: NSViewController, NSMenuItemValidation {
    private let engine: Engine
    private var page: Page?

    private let addressBar = NSTextField()
    private let goButton = NSButton(title: "Go", target: nil, action: nil)
    private let backButton = NSButton(title: "◀", target: nil, action: nil)
    private let forwardButton = NSButton(title: "▶", target: nil, action: nil)
    private let reloadButton = NSButton(title: "⟳", target: nil, action: nil)
    private let statusLabel = NSTextField(labelWithString: "Ready")
    private let contentView = PageSurfaceView(frame: .zero)
    private var animTimer: Timer?
    private var lastViewportSize = CGSize.zero
    private var lastScale: CGFloat = 0
    private var lastScrollAt = Date.distantPast
    private var searchNode: UInt32 = 0
    private var searchText = ""
    /// True while a load runs off the main thread; the page must not be touched
    /// (or presented) during that window.
    private var loading = false

    init(engine: Engine) {
        self.engine = engine
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        return nil
    }

    override func loadView() {
        view = NSView(frame: NSRect(x: 0, y: 0, width: 1280, height: 800))
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        buildToolbar()
        buildContent()

        page = engine.makePage()
        enableFrameIsolation()
        loadFixture()
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        renderCurrentPage()
    }

    /// Run an engine load on the engine's own queue and present the result on
    /// the main thread. The engine is single-threaded, so the work happens
    /// there; the window stays responsive while it runs (~2 s for a real page).
    private func performLoad(
        _ description: String,
        _ start: @escaping (@escaping (String?) -> Void) -> Void,
        after: (() -> Void)? = nil
    ) {
        guard !loading else { return }
        loading = true
        statusLabel.stringValue = description
        view.window?.displayIfNeeded()
        start { [weak self] failure in
            guard let self else { return }
            self.loading = false
            if let failure {
                self.statusLabel.stringValue = "Load failed: \(failure)"
                return
            }
            after?()
            // The new document may have a new viewport requirement.
            self.lastViewportSize = .zero
            self.renderCurrentPage()
            self.updateStatus()
            self.startAnimLoop()
        }
    }

    /// ADR 0010: cross-site iframes run in their own renderer process once the
    /// shell installs a frame loader. The in-process engine has no second
    /// process to put them in, so isolation only applies to the out-of-process
    /// backend; without it a frame of another site stays in the parent's
    /// renderer, as before.
    private func enableFrameIsolation() {
        guard let page, page.isRemote else { return }
        if !page.setFrameIsolation(true) {
            NSLog("frame isolation unavailable: \(SFResult.lastError() ?? "unknown")")
        }
    }

    /// Load Google as the default home page, then render.
    private func loadFixture() {
        guard let page else { return }
        let home = "https://www.croissantlabs.com/en"
        addressBar.stringValue = home
        performLoad("Loading \(home)…", { done in page.loadURLAsync(home, completion: done) }) { [weak self] in
            self?.setupSearch()
        }
    }

    private func setupSearch() {
        guard let page else { return }
        let _ = page.evalString("window.__sfSearch = document.querySelector('.gLFyf') || document.querySelector('textarea') || document.querySelector('input[name=q]')")
        searchNode = UInt32(page.evalNumber("window.__sfSearch ? window.__sfSearch.__nodeId : 0"))
        NSLog("SF searchNode=\(searchNode) tag=\(page.evalString("window.__sfSearch ? window.__sfSearch.tagName : 'none'") ?? "?")")
        contentView.onKey = { [weak self] event in self?.handleKey(event) }
        NSLog("SF searchNode=\(searchNode)")
        if searchNode > 0 {
            page.dispatch(nodeId: searchNode, type: "focus")
        }
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        // Make the page surface first responder so it receives key events.
        view.window?.makeFirstResponder(contentView)
    }

    private func handleKey(_ event: NSEvent) {
        guard let page else { return }
        // The page's own keyboard first: a click on a text control focuses it,
        // and the engine edits it and repaints. What it takes, the shell leaves
        // alone — the search-box fallback below is only for pages that do not
        // take the key themselves.
        if let key = ShellInput.engineKey(keyCode: event.keyCode, characters: event.characters),
           page.key(key) {
            presentCurrentFrame()
            return
        }
        guard searchNode > 0 else { return }
        if event.keyCode == 13 { // Enter -> search
            let q = searchText.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
            searchText = ""
            let _ = page.evalString("var e=document.querySelector('textarea.gLFyf, input[name=q], .gLFyf'); if(e) e.value=''")
            let target = "https://www.google.com/search?q=\(q)"
            addressBar.stringValue = target
            performLoad("Searching…", { done in page.loadURLAsync(target, completion: done) })
        } else if let chars = event.characters, !chars.isEmpty {
            searchText += chars
            let _ = page.evalString("var e=document.querySelector('textarea.gLFyf, input[name=q], .gLFyf'); if(e) e.value=\"\(searchText)\"")
            renderCurrentPage()
        }
    }


    /// Advance time-based CSS animations without saturating the main thread: a
    /// full style + layout pass costs ~35 ms on a real page, so tick
    /// adaptively, only while something actually animates, and skip ticks while
    /// the user is scrolling so input never queues behind a render.
    private func startAnimLoop() {
        scheduleAnimTick(after: 1.0 / 60.0)
    }

    private func scheduleAnimTick(after delay: TimeInterval) {
        animTimer?.invalidate()
        animTimer = Timer.scheduledTimer(withTimeInterval: delay, repeats: false) { [weak self] _ in
            guard let self, let page = self.page, !self.loading else { return }
            let started = CFAbsoluteTimeGetCurrent()
            let scrolling = Date().timeIntervalSince(self.lastScrollAt) < 0.2
            if !scrolling && page.hasAnimations {
                page.render()
                self.presentCurrentFrame()
            }
            let elapsed = CFAbsoluteTimeGetCurrent() - started
            self.scheduleAnimTick(after: max(1.0 / 60.0, elapsed * 1.5))
        }
    }

    /// Push engine pixels to the surface view, sized to the current viewport.
    private func renderCurrentPage() {
        guard let page, !loading else { return }
        let size = contentView.bounds.size
        let w = max(1, UInt32(size.width))
        let h = max(1, UInt32(size.height))
        // Style + layout dominate a render (~35 ms on a real page), so only
        // re-run them when the viewport actually changed.
        // The viewport is in points (CSS pixels); the scale tells the engine to
        // rasterize the frame at the display's resolution. A window dragged to
        // another display changes the scale, so it is part of the cache key.
        let scale = ShellGeometry.clampedScale(
            contentView.window?.backingScaleFactor
                ?? NSScreen.main?.backingScaleFactor
                ?? 1
        )
        if size != lastViewportSize || scale != lastScale {
            lastViewportSize = size
            lastScale = scale
            page.setViewport(width: w, height: h, scale: Float(scale))
        }
        if ProcessInfo.processInfo.environment["SF_DUMP"] != nil, page.displayItems >= 0 {
            let dump = "viewport=\(w)x\(h) display_items=\(page.displayItems) nodes=\(page.nodeCount)\n" + (page.textRunsJSON() ?? "")
            try? dump.write(to: URL(fileURLWithPath: "/tmp/sf_dump.txt"), atomically: true, encoding: .utf8)
        }
        presentCurrentFrame()
    }

    /// Blit the engine's current frame without re-running style or layout.
    private func presentCurrentFrame() {
        guard let page, !loading else { return }
        contentView.present(
            width: page.pixelWidth,
            height: page.pixelHeight,
            textRunsJSON: page.textRunsJSON()
        ) { dst, count in
            page.copyPixels(into: dst, capacity: count)
        }
    }

    /// Simulate a click on the page's button (M2 demo of event dispatch).
    @objc private func simulateClick() {
        guard let page else { return }
        let nodeId = page.evalNumber("document.getElementById('inc').__nodeId")
        if nodeId > 0 {
            page.dispatch(nodeId: UInt32(nodeId), type: "click")
            renderCurrentPage()
            updateStatus()
        }
    }

    private func buildToolbar() {
        addressBar.placeholderString = "Search or enter address"
        addressBar.bezelStyle = .roundedBezel
        addressBar.target = self
        addressBar.action = #selector(goPressed)
        addressBar.translatesAutoresizingMaskIntoConstraints = false

        goButton.target = self
        goButton.action = #selector(goPressed)
        goButton.translatesAutoresizingMaskIntoConstraints = false

        backButton.target = self
        backButton.action = #selector(backPressed)
        forwardButton.target = self
        forwardButton.action = #selector(forwardPressed)
        reloadButton.target = self
        reloadButton.action = #selector(reloadPressed)
        backButton.isEnabled = false
        forwardButton.isEnabled = false
        for b in [backButton, forwardButton, reloadButton] {
            b.bezelStyle = .rounded
            b.translatesAutoresizingMaskIntoConstraints = false
        }

        statusLabel.font = .systemFont(ofSize: 11)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        let toolbar = NSStackView(views: [backButton, forwardButton, reloadButton, addressBar, goButton])
        toolbar.orientation = .horizontal
        toolbar.spacing = 8
        toolbar.translatesAutoresizingMaskIntoConstraints = false

        view.addSubview(toolbar)
        view.addSubview(statusLabel)

        NSLayoutConstraint.activate([
            toolbar.topAnchor.constraint(equalTo: view.topAnchor, constant: 8),
            toolbar.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 12),
            toolbar.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -12),

            reloadButton.widthAnchor.constraint(equalToConstant: 32),
            backButton.widthAnchor.constraint(equalToConstant: 32),
            forwardButton.widthAnchor.constraint(equalToConstant: 32),

            statusLabel.topAnchor.constraint(equalTo: toolbar.bottomAnchor, constant: 6),
            statusLabel.leadingAnchor.constraint(equalTo: toolbar.leadingAnchor),
            statusLabel.trailingAnchor.constraint(equalTo: toolbar.trailingAnchor),
        ])
    }

    private func buildContent() {
        contentView.translatesAutoresizingMaskIntoConstraints = false
        contentView.wantsLayer = true
        contentView.layer?.backgroundColor = NSColor.textBackgroundColor.cgColor
        view.addSubview(contentView)

        // Clicks hit-test the engine's layout and follow links.
        let gr = NSClickGestureRecognizer(target: self, action: #selector(contentClicked(_:)))
        contentView.addGestureRecognizer(gr)

        // Scroll wheel -> engine scroll offset (the engine renders a
        // viewport-sized buffer; we translate the page by the scroll offset).
        contentView.onScroll = { [weak self] event in self?.handleScroll(event) }

        // Pointer moves drive `:hover`; the engine repaints only when the
        // element under the pointer changes.
        contentView.onMouseMove = { [weak self] point in self?.handleMouseMove(point) }

        NSLayoutConstraint.activate([
            contentView.topAnchor.constraint(equalTo: statusLabel.bottomAnchor, constant: 8),
            contentView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            contentView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            contentView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    @objc private func contentClicked(_ gr: NSClickGestureRecognizer) {
        // A load owns the engine thread; hit-testing would wait for it.
        guard !loading else { return }
        view.window?.makeFirstResponder(contentView)
        // The surface is unflipped (bottom-left origin) while the engine takes
        // points top-down in CSS pixels; the conversion lives in ShellGeometry.
        let p = ShellGeometry.enginePoint(
            viewPoint: gr.location(in: contentView),
            surface: contentView.bounds.size
        )
        follow(linkAtX: Float(p.x), y: Float(p.y))
    }

    /// Hands a pointer position to the engine so `:hover` rules follow it.
    private func handleMouseMove(_ p: NSPoint) {
        guard !loading, let page else { return }
        let q = ShellGeometry.enginePoint(viewPoint: p, surface: contentView.bounds.size)
        if page.mouseMoved(x: Float(q.x), y: Float(q.y)) {
            presentCurrentFrame()
        }
    }

    /// Follows a link when the click landed on one; otherwise shows whatever the
    /// page's own click handlers changed.
    private func follow(linkAtX x: Float, y: Float) {
        guard let page else { return }
        guard let navigation = page.click(x: x, y: y) else {
            // A click may move focus (`:focus`, `:focus-within`) or change the
            // DOM, so the page is restyled, not just re-blitted.
            renderCurrentPage()
            updateStatus()
            return
        }
        addressBar.stringValue = navigation.url
        performLoad("Loading \(navigation.url)…", { done in
            page.loadURLAsync(
                navigation.url,
                referrerPolicy: navigation.referrerPolicy,
                completion: done
            )
        })
    }

    /// Accumulate the wheel delta into the engine scroll offset and present the
    /// new frame. `scrollingDeltaY` is negative when scrolling down (revealing
    /// lower content), so we subtract it to increase the offset.
    private func handleScroll(_ event: NSEvent) {
        guard let page, !loading else { return }
        // Trackpads report pixel deltas; a classic wheel reports line counts
        // (±1 per notch), which would otherwise move the page by one pixel.
        let deltaY = ShellGeometry.scrollDelta(
            hasPreciseDeltas: event.hasPreciseScrollingDeltas,
            deltaY: event.scrollingDeltaY
        )
        // A wheel over an isolated cross-site frame scrolls that frame's own
        // document (ADR 0010); only the rest of the surface scrolls the page.
        // The surface is unflipped, so flip y the way hit-testing does.
        let p = ShellGeometry.enginePoint(
            viewPoint: contentView.convert(event.locationInWindow, from: nil),
            surface: contentView.bounds.size
        )
        if page.scrollChild(x: Float(p.x), y: Float(p.y), dy: -Float(deltaY)) {
            lastScrollAt = Date()
            presentCurrentFrame()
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
    }

    @objc func backPressed() {
        guard let page else { return }
        performLoad("Going back…", { done in page.goBackAsync { done($0 ? nil : "no history") } })
    }

    @objc func forwardPressed() {
        guard let page else { return }
        performLoad("Going forward…", { done in page.goForwardAsync { done($0 ? nil : "no history") } })
    }

    /// Reload the current history entry in place (⌘R, or the toolbar button).
    @objc func reloadPressed() {
        guard let page else { return }
        performLoad("Reloading…", { done in page.reloadAsync(completion: done) })
    }

    /// ⌘L: put the keyboard in the address bar with its text selected.
    @objc func focusAddressBar() {
        view.window?.makeFirstResponder(addressBar)
        addressBar.selectText(nil)
    }

    @objc private func goPressed() {
        guard let page else { return }
        var urlString = addressBar.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !urlString.isEmpty else { return }
        if !(urlString.hasPrefix("file://") || urlString.hasPrefix("http://") || urlString.hasPrefix("https://")) {
            if urlString.contains(" ") {
                let q = urlString.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? urlString
                urlString = "https://www.google.com/search?q=\(q)"
            } else {
                urlString = "https://\(urlString)"
            }
            addressBar.stringValue = urlString
        }
        let target = urlString
        performLoad("Loading \(target)…", { done in
            if target.hasPrefix("file://") {
                page.loadFileAsync(target, completion: done)
            } else {
                page.loadURLAsync(target, completion: done)
            }
        })
    }

    // Menu items target the responder chain; re-validation keeps Back and
    // Forward greyed out exactly when the engine has nowhere to go.
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        if menuItem.action == #selector(backPressed) {
            return page?.canGoBack() ?? false
        }
        if menuItem.action == #selector(forwardPressed) {
            return page?.canGoForward() ?? false
        }
        if menuItem.action == #selector(reloadPressed) {
            return page != nil && !loading
        }
        return true
    }

    private func updateStatus() {
        guard let page else {
            statusLabel.stringValue = "No page"
            return
        }
        let state = page.state()?.rawValue ?? "unknown"
        let count = engine.pageCount()
        statusLabel.stringValue = "State: \(state)  ·  Nodes: \(page.nodeCount)  ·  Items: \(page.displayItems)  ·  Pages: \(count)  ·  M10"
        backButton.isEnabled = page.canGoBack()
        forwardButton.isEnabled = page.canGoForward()
    }
}

