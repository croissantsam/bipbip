// BrowserViewController.swift — minimal browser shell UI.
//
// The UI layer owns no engine logic. It forwards commands to the engine and
// renders engine-reported state. Page content rendering arrives in M1+.

import AppKit

final class BrowserViewController: NSViewController {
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
    private var lastScrollAt = Date.distantPast
    private var searchNode: UInt32 = 0
    private var searchText = ""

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
        loadFixture()
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        renderCurrentPage()
    }

    /// Load Google as the default home page, then render.
    private func loadFixture() {
        guard let page else { return }
        let home = "https://www.croissantlabs.com/en"
        let r = page.loadURL(home)
        if !r.ok {
            statusLabel.stringValue = "Load failed: \(SFResult.lastError() ?? "?")"
        }
        addressBar.stringValue = home
        renderCurrentPage()
        updateStatus()
        startAnimLoop()
        setupSearch()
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
        guard let page, searchNode > 0 else { return }
        if event.keyCode == 13 { // Enter -> search
            let q = searchText.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
            searchText = ""
            let _ = page.evalString("var e=document.querySelector('textarea.gLFyf, input[name=q], .gLFyf'); if(e) e.value=''")
            addressBar.stringValue = "https://www.google.com/search?q=\(q)"
            let r = page.loadURL("https://www.google.com/search?q=\(q)")
            if !r.ok { statusLabel.stringValue = "Search failed" }
            renderCurrentPage()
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
            guard let self, let page = self.page else { return }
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
        guard let page else { return }
        let size = contentView.bounds.size
        let w = max(1, UInt32(size.width))
        let h = max(1, UInt32(size.height))
        // Style + layout dominate a render (~35 ms on a real page), so only
        // re-run them when the viewport actually changed.
        if size != lastViewportSize {
            lastViewportSize = size
            page.setViewport(width: w, height: h, scale: Float(NSScreen.main?.backingScaleFactor ?? 1))
        }
        if ProcessInfo.processInfo.environment["SF_DUMP"] != nil, page.displayItems >= 0 {
            let dump = "viewport=\(w)x\(h) display_items=\(page.displayItems) nodes=\(page.nodeCount)\n" + (page.textRunsJSON() ?? "")
            try? dump.write(to: URL(fileURLWithPath: "/tmp/sf_dump.txt"), atomically: true, encoding: .utf8)
        }
        presentCurrentFrame()
    }

    /// Blit the engine's current frame without re-running style or layout.
    private func presentCurrentFrame() {
        guard let page else { return }
        if let pixels = page.copyPixels() {
            contentView.present(pixels: pixels, width: page.pixelWidth, height: page.pixelHeight, textRunsJSON: page.textRunsJSON())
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

        // A click anywhere dispatches a click to the page's button (M2 demo).
        let gr = NSClickGestureRecognizer(target: self, action: #selector(contentClicked))
        contentView.addGestureRecognizer(gr)

        // Scroll wheel -> engine scroll offset (the engine renders a
        // viewport-sized buffer; we translate the page by the scroll offset).
        contentView.onScroll = { [weak self] event in self?.handleScroll(event) }

        NSLayoutConstraint.activate([
            contentView.topAnchor.constraint(equalTo: statusLabel.bottomAnchor, constant: 8),
            contentView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            contentView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            contentView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    @objc private func contentClicked() {
        view.window?.makeFirstResponder(contentView)
        simulateClick()
    }

    /// Accumulate the wheel delta into the engine scroll offset and present the
    /// new frame. `scrollingDeltaY` is negative when scrolling down (revealing
    /// lower content), so we subtract it to increase the offset.
    private func handleScroll(_ event: NSEvent) {
        guard let page else { return }
        // Trackpads report pixel deltas; a classic wheel reports line counts
        // (±1 per notch), which would otherwise move the page by one pixel.
        let deltaY = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY : event.scrollingDeltaY * 24.0
        let maxScroll = max(0, page.contentHeight - Float(contentView.bounds.height))
        let next = page.scrollY - Float(deltaY)
        // Engine-side scroll only re-rasterizes its cached layout (~1.5 ms), so
        // no full pipeline run is needed here.
        page.setScroll(min(max(0, next), maxScroll))
        lastScrollAt = Date()
        presentCurrentFrame()
    }

    @objc private func backPressed() {
        guard let page else { return }
        if page.goBack() { addressBar.stringValue = ""; renderCurrentPage(); updateStatus() }
    }

    @objc private func forwardPressed() {
        guard let page else { return }
        if page.goForward() { renderCurrentPage(); updateStatus() }
    }

    @objc private func goPressed() {
        guard let page else { return }
        let urlString = addressBar.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !urlString.isEmpty else { return }
        let result: SFResult
        if urlString.hasPrefix("file://") {
            result = page.loadFile(urlString)
        } else if urlString.hasPrefix("http://") || urlString.hasPrefix("https://") {
            result = page.loadURL(urlString)
        } else if urlString.contains(" ") {
            // No scheme and contains spaces -> treat as a search query.
            let q = urlString.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? urlString
            addressBar.stringValue = "https://www.google.com/search?q=\(q)"
            result = page.loadURL("https://www.google.com/search?q=\(q)")
        } else {
            // Looks like a domain -> https.
            addressBar.stringValue = "https://\(urlString)"
            result = page.loadURL("https://\(urlString)")
        }
        if !result.ok {
            let msg = SFResult.lastError() ?? "navigation failed"
            statusLabel.stringValue = "Cannot load yet: \(msg)"
        }
        renderCurrentPage()
        updateStatus()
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