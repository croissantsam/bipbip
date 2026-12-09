// BrowserViewController.swift — the browser's chrome: tabs, toolbar, surface.
//
// The UI layer owns no engine logic. It forwards commands to the engine and
// renders engine-reported state. Each tab owns its own page, so switching tabs
// changes which page the chrome and the surface show; the engine keeps every
// page's layout and pixels.

import AppKit

final class BrowserViewController: NSViewController, NSMenuItemValidation, NSTextFieldDelegate {
    /// What the tab shortcuts ask for; kept while a load runs. `close` carries
    /// the tab a × or a middle click pointed at (nil for ⌘W, which closes
    /// whichever tab is active when it runs): a tab is held by identity because
    /// closings queued ahead of it shift indices.
    private enum TabCommand {
        case open
        case close(ShellTab?)
        case reopen

        var name: String {
            switch self {
            case .open: return "⌘T"
            case .close(let tab): return tab == nil ? "⌘W" : "×"
            case .reopen: return "⇧⌘T"
            }
        }
    }

    private let engine: Engine
    /// The document a new tab opens.
    private let home: String
    /// The bookmark list the Signets menu shows; the store is the persistent
    /// one, and every write of it happens on a menu action, never in a frame.
    private let bookmarks: BookmarksStore

    /// Every tab, in strip order; the active one is what the chrome shows.
    private(set) var tabs: [ShellTab] = []
    private(set) var activeIndex = 0
    /// Tabs closed this session, most recent last, so ⇧⌘T can bring one back.
    private struct ClosedTab {
        let url: String
        /// Where it sat, so reopening puts it back among its neighbours.
        let index: Int
    }
    private var closedTabs: [ClosedTab] = []
    var activeTab: ShellTab? {
        tabs.indices.contains(activeIndex) ? tabs[activeIndex] : nil
    }
    /// The active tab's page: the one the surface renders and the engine reads.
    var page: Page? { activeTab?.page }

    /// The caption the window shows: the active tab's title, or a fallback.
    private(set) var currentTitle = WindowTitle.fallback
    /// The state line the status label shows for the active tab: what a load is
    /// holding back, then the link under the pointer (or the page state). What
    /// waits comes first because the label truncates at its end and the base
    /// line is long, so a pending press has to survive a narrow window.
    var currentStatus: String {
        let base = hoverURL ?? statusText
        return pendingSummary.map { "Waiting: \($0)  ·  \(base)" } ?? base
    }
    /// The page state without the waiting summary; a load's queue goes in front
    /// of it.
    private var statusText = "Ready"
    /// The link under the pointer, shown in place of the page state as a
    /// browser does; nil when the pointer is not on a link.
    private var hoverURL: String?
    /// The URL the address bar shows.
    var currentAddress: String { addressBar.stringValue }

    let addressBar = NSTextField()
    private let goButton = NSButton(title: "Go", target: nil, action: nil)
    private let backButton = NSButton(title: "◀", target: nil, action: nil)
    private let forwardButton = NSButton(title: "▶", target: nil, action: nil)
    private let reloadButton = NSButton(title: "⟳", target: nil, action: nil)
    let statusLabel = NSTextField(labelWithString: "Ready")
    private let tabScroll = NSScrollView()
    private let tabStrip = NSStackView()
    /// The tab commands that arrived while a load owned the engine, in order;
    /// ⌘T and ⌘W are never lost, they run when the load ends.
    private var pendingTabCommands: [TabCommand] = []
    /// The tab the user last clicked during a load: only where to end up
    /// matters, so clicks replace each other instead of stacking.
    private var pendingSelection: Int?
    /// What navigation asked for during a load (an address, ⟳, ◀, ▶); the last
    /// one wins for the same reason. It runs once the tabs have settled.
    private var pendingNavigation: PendingNavigation?
    /// Where the pointer last was and how far the wheel turned during a load.
    /// A pointer position is a state, so the last one wins; a scroll is a
    /// displacement, so its deltas add up.
    private var pendingPointer: NSPoint?
    private var pendingWheel: (dy: CGFloat, point: NSPoint)?

    private enum PendingNavigation {
        case address(String)
        case reload
        case back
        case forward

        var name: String {
            switch self {
            case .address: return "address"
            case .reload: return "⟳"
            case .back: return "◀"
            case .forward: return "▶"
            }
        }
    }
    /// The title button and the × that make one tab, with the position they
    /// stand for so a middle click can name it.
    private final class TabItemView: NSStackView {
        var tabIndex = 0
    }
    private let newTabButton = NSButton(title: "+", target: nil, action: nil)
    private let contentView = PageSurfaceView(frame: .zero)
    private var animTimer: Timer?
    /// The idle check: a tab nobody is touching still has a renderer, and one
    /// that dies while the user reads must show up on the status line without a
    /// click or a reload. One non-blocking pass per tab, twice a second.
    private var idleTimer: DispatchSourceTimer?
    /// How often an idle tab checks that its renderer is alive: slow enough to
    /// disappear in CPU time, fast enough that a crash is visible while the
    /// user is still looking at the page.
    static let idleCheckInterval: TimeInterval = 0.5
    private var lastViewportSize = CGSize.zero
    private var lastScale: CGFloat = 0
    private var lastScrollAt = Date.distantPast
    /// True while a load runs off the main thread; the page must not be touched
    /// (or presented) during that window, so tabs cannot change either.
    private var loading = false
    /// The surface shown while a load runs and when it fails. Its retry button
    /// carries the current load's request, so there is no second copy of it.
    private(set) lazy var overlay = LoadOverlayView()

    /// The document a new tab opens when nothing else names one.
    static let homeURL = "https://browserbench.org/Speedometer3.1/"

    init(
        engine: Engine,
        home: String = BrowserViewController.homeURL,
        bookmarks: BookmarksStore = BookmarksStore()
    ) {
        self.engine = engine
        self.home = home
        self.bookmarks = bookmarks
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        return nil
    }

    deinit {
        idleTimer?.cancel()
    }

    override func loadView() {
        view = NSView(frame: NSRect(x: 0, y: 0, width: 1280, height: 800))
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        buildToolbar()
        buildContent()
        startIdleChecks()
        addTab(loading: home)
        refreshBookmarksMenu()
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        if tabStrip.frame.height != tabScroll.contentSize.height {
            tabStrip.frame.size.height = tabScroll.contentSize.height
        }
        renderCurrentPage()
    }

    // MARK: - Tabs

    /// Add a tab with its own page, make it active, and start loading `url`.
    /// A load owns the engine thread while it runs, so this expects no load in
    /// flight; the commands and clicks wait instead (see `request`).
    func addTab(loading url: String) {
        addTab(loading: url, referrerPolicy: nil, at: tabs.count)
    }

    /// Add a tab at `index` (clamped), make it active, and load `url` with the
    /// referrer policy the link that opened it named.
    private func addTab(loading url: String, referrerPolicy: String?, at index: Int) {
        guard !loading else { return }
        let tab = ShellTab(page: engine.makePage(), url: url)
        let at = min(max(0, index), tabs.count)
        tabs.insert(tab, at: at)
        activeIndex = at
        isolateFrames(in: tab)
        rebuildTabStrip()
        revealActiveTab()
        load(url, referrerPolicy: referrerPolicy)
    }

    /// ⌘T: a fresh tab on the home page.
    @objc func newTab() { request(.open) }

    /// ⌘W: close the active tab and show its neighbour; the last one closes the
    /// window instead (with no window, as in tests, the tab stays).
    @objc func closeTab() { request(.close(nil)) }

    /// The × on a tab: close that tab, whether or not it is the active one.
    @objc private func closeTabButton(_ sender: NSButton) {
        closeTabAt(sender.tag)
    }

    /// A middle click on a tab closes it, as in every other browser.
    @objc func middleClickTab(_ sender: NSClickGestureRecognizer) {
        guard let row = sender.view as? TabItemView else { return }
        closeTabAt(row.tabIndex)
    }

    /// Close one tab by position; during a load this waits like ⌘W does. The
    /// tab itself is queued, so a closing ahead of it cannot renumber it.
    func closeTabAt(_ index: Int) {
        guard tabs.indices.contains(index) else { return }
        request(.close(tabs[index]))
    }

    /// ⇧⌘T: bring back the last tab closed, at the place it had.
    @objc func reopenClosedTab() { request(.reopen) }

    private func reopenLastClosedTab() {
        guard let closed = closedTabs.popLast() else { return }
        addTab(loading: closed.url, referrerPolicy: nil, at: closed.index)
    }

    private func run(_ command: TabCommand) {
        switch command {
        case .open:
            addTab(loading: home)
        case .close(let tab):
            if let tab = tab ?? activeTab { close(tab) }
        case .reopen:
            reopenLastClosedTab()
        }
    }

    /// A tab command: run it now, or keep it for when the load ends. Each press
    /// is its own tab, so these stack.
    private func request(_ command: TabCommand) {
        guard !loading else {
            pendingTabCommands.append(command)
            refreshStatus()
            return
        }
        run(command)
    }

    /// Close `tab` and show its neighbour. The last one closes the window
    /// instead; what closes is remembered for ⇧⌘T.
    private func close(_ tab: ShellTab) {
        guard let index = tabs.firstIndex(where: { $0 === tab }) else { return }
        guard tabs.count > 1 else {
            view.window?.performClose(nil)
            return
        }
        closedTabs.append(ClosedTab(url: tab.url, index: index))
        if closedTabs.count > 20 { closedTabs.removeFirst() }
        tabs.remove(at: index)
        // Closing a tab to the left of the shown one shifts it into its place;
        // closing the shown one reveals the next, or the last.
        if index < activeIndex {
            activeIndex -= 1
        } else if index == activeIndex {
            activeIndex = min(activeIndex, tabs.count - 1)
        }
        showActiveTab()
    }

    /// Run what arrived during a load: the waiting click first, while its index
    /// still names the tab the user pointed at (the closings below shift
    /// indices), then ⌘T/⌘W, then the navigation asked for last — it applies to
    /// whatever is showing by then, so an address waiting behind a ⌘T lands in
    /// the new tab once that tab's own load ends — and last the pointer and the
    /// wheel, replayed on the page the drain leaves showing. Opening a tab
    /// starts a load of its own, which stops the drain, so what is left waits.
    private func runPendingRequests() {
        while !loading {
            // A click is only recorded during a load, when no tab can be added
            // or closed, so the index still names the tab that was clicked.
            if let index = pendingSelection {
                pendingSelection = nil
                showTab(at: index)
                continue
            }
            if pendingTabCommands.isEmpty { break }
            run(pendingTabCommands.removeFirst())
        }
        if !loading, let navigation = pendingNavigation {
            pendingNavigation = nil
            run(navigation)
        }
        replayPendingInput()
        // Whatever the drain emptied is no longer on the line.
        refreshStatus()
    }

    /// Replay what the pointer and the wheel asked while a load ran, the wheel
    /// first so the pointer is hit-tested against the content the scroll
    /// revealed. A navigation that started a load of its own leaves both waiting.
    private func replayPendingInput() {
        guard !loading else { return }
        if let wheel = pendingWheel {
            pendingWheel = nil
            scroll(by: wheel.dy, at: wheel.point)
        }
        if let point = pendingPointer {
            pendingPointer = nil
            movePointer(to: point)
        }
    }

    /// Show a tab: its address, title and state replace the previous one's.
    /// A click during a load switches as soon as the load ends.
    func selectTab(at index: Int) {
        guard tabs.indices.contains(index), index != activeIndex else { return }
        guard !loading else {
            pendingSelection = index
            refreshStatus()
            return
        }
        showTab(at: index)
    }

    private func showTab(at index: Int) {
        activeIndex = index
        showActiveTab()
        view.window?.makeFirstResponder(contentView)
    }

    @objc private func selectTabButton(_ sender: NSButton) {
        selectTab(at: sender.tag)
    }

    /// ⌘1…⌘9: show that tab, with ⌘9 meaning the last one whatever the count.
    @objc func selectTabNumber(_ sender: NSMenuItem) {
        let index = sender.tag == 9 ? tabs.count - 1 : sender.tag - 1
        selectTab(at: index)
    }

    /// ⌃Tab: the next tab, wrapping at the end.
    @objc func selectNextTab() { cycleTab(by: 1) }

    /// ⌃⇧Tab: the previous tab, wrapping at the start.
    @objc func selectPreviousTab() { cycleTab(by: -1) }

    /// Cycle from what the user last asked for, not from the tab on screen: two
    /// ⌃Tabs during one load move two tabs, not to the same neighbour twice.
    private func cycleTab(by delta: Int) {
        guard tabs.count > 1 else { return }
        let from = pendingSelection ?? activeIndex
        let next = (from + delta + tabs.count) % tabs.count
        if loading {
            pendingSelection = next
            refreshStatus()
        } else if next != activeIndex {
            showTab(at: next)
        }
    }

    /// Point the chrome and the surface at the active tab. Its page kept its
    /// own scroll and viewport while it was in the background; the viewport is
    /// re-applied because the window may have been resized meanwhile.
    private func showActiveTab() {
        lastViewportSize = .zero
        hoverURL = nil
        refreshAddress()
        rebuildTabStrip()
        renderCurrentPage()
        updateStatus()
        if let tab = activeTab { showOverlay(for: tab) }
        revealActiveTab()
    }

    /// Scroll the strip so the active tab is fully visible: a tab opened at the
    /// end can sit past the right edge.
    private func revealActiveTab() {
        guard tabStrip.arrangedSubviews.indices.contains(activeIndex) else { return }
        let button = tabStrip.arrangedSubviews[activeIndex]
        let visible = tabScroll.contentView.bounds
        guard !visible.contains(button.frame) else { return }
        let x = max(0, min(button.frame.minX - 8, tabStrip.frame.width - visible.width))
        tabScroll.contentView.scroll(to: NSPoint(x: x, y: 0))
        tabScroll.reflectScrolledClipView(tabScroll.contentView)
    }

    /// The overlay carries the active tab's own load: its spinner while one
    /// runs, or the failure and its retry afterwards. Showing a tab re-applies
    /// its state, so a failure stays with the tab that hit it.
    private func showOverlay(for tab: ShellTab) {
        overlay.onRetry = tab.failure?.retry
        if let failure = tab.failure {
            overlay.mode = .failure(
                "Could not load the page.\n\(failure.message)",
                canRetry: failure.retry != nil
            )
        } else {
            overlay.mode = nil
        }
    }

    private func rebuildTabStrip() {
        for view in tabStrip.arrangedSubviews {
            tabStrip.removeArrangedSubview(view)
            view.removeFromSuperview()
        }
        for (index, tab) in tabs.enumerated() {
            tabStrip.addArrangedSubview(tabItem(tab, index: index))
        }
        tabStrip.addArrangedSubview(newTabButton)
        layoutTabStrip()
    }

    /// One tab in the strip: the title button that selects it, the × that
    /// closes it, and a middle-click target over the pair.
    private func tabItem(_ tab: ShellTab, index: Int) -> TabItemView {
        let select = NSButton(
            title: tab.stripLabel,
            target: self,
            action: #selector(selectTabButton(_:))
        )
        select.identifier = .init("tab-\(index)")
        select.tag = index
        select.bezelStyle = .rounded
        select.controlSize = .small
        select.font = .systemFont(ofSize: 11)
        select.setButtonType(.pushOnPushOff)
        select.state = index == activeIndex ? .on : .off

        let close = NSButton(title: "×", target: self, action: #selector(closeTabButton(_:)))
        close.identifier = .init("close-tab-\(index)")
        close.tag = index
        close.bezelStyle = .inline
        close.controlSize = .small
        close.font = .systemFont(ofSize: 11)
        close.toolTip = "Close Tab"
        close.setAccessibilityLabel("Close Tab")

        let row = TabItemView(views: [select, close])
        row.orientation = .horizontal
        row.spacing = 0
        row.tabIndex = index
        let middle = NSClickGestureRecognizer(target: self, action: #selector(middleClickTab(_:)))
        // Button mask bit 2 is the middle button (bit 0 is the left one).
        middle.buttonMask = 1 << 2
        row.addGestureRecognizer(middle)
        return row
    }

    /// Size the strip to its buttons, at the height it is shown, so the scroll
    /// view scrolls sideways instead of clipping the tabs that overflow.
    private func layoutTabStrip() {
        tabStrip.layoutSubtreeIfNeeded()
        tabStrip.frame = NSRect(
            x: 0,
            y: 0,
            width: tabStrip.fittingSize.width,
            height: max(1, tabScroll.contentSize.height)
        )
    }

    // MARK: - Loading

    /// Run an engine load on the engine's own queue and present the result on
    /// the main thread. The engine is single-threaded, so the work happens
    /// there; the window stays responsive while it runs (~2 s for a real page).
    ///
    /// A load announces itself with the overlay's spinner (the page stays
    /// visible underneath) and a failure leaves the message and, when `retry`
    /// says so, a button that re-issues the very same request.
    private func performLoad(
        _ description: String,
        _ start: @escaping (@escaping (String?) -> Void) -> Void,
        retry: (() -> Void)? = nil
    ) {
        guard !loading, activeTab != nil else { return }
        loading = true
        // A load leaves the link the pointer was over behind.
        hoverURL = nil
        setStatus(description)
        overlay.mode = .loading(description)
        view.window?.displayIfNeeded()
        start { [weak self] failure in
            guard let self else { return }
            self.loading = false
            // No tab can change while a load runs, so the load that finished
            // belongs to the tab still showing.
            guard let tab = self.activeTab else { return }
            if let failure {
                tab.failure = LoadFailure(message: failure, retry: retry)
                self.showOverlay(for: tab)
                self.updateStatus()
                self.runPendingRequests()
                self.reportSmoke()
                return
            }
            tab.failure = nil
            self.showOverlay(for: tab)
            // The engine knows where it landed — a history step loads another
            // entry without creating one — so the tab and the address bar follow
            // the entry shown, not the URL that was asked for.
            tab.url = tab.page.currentURL() ?? tab.url
            self.refreshAddress()
            // The new document may have a new viewport requirement.
            self.lastViewportSize = .zero
            self.renderCurrentPage()
            self.updateStatus()
            self.startAnimLoop()
            self.runPendingRequests()
            self.reportSmoke()
        }
    }

    /// `SF_SMOKE=<path>`: write what the surface shows once the first load
    /// settles, then quit. A script cannot read a launched app's window, so the
    /// Release smoke check (`scripts/smoke-release.sh`) asks the app itself.
    /// The path is read once: without the variable this is a nil check.
    private static let smokeReportPath = ProcessInfo.processInfo.environment["SF_SMOKE"]

    private func reportSmoke() {
        guard let path = Self.smokeReportPath else { return }
        let mode: String
        var message = ""
        switch overlay.mode {
        case .loading: mode = "loading"
        case .failure(let text, _): mode = "failure"; message = text
        case nil: mode = "none"
        }
        let lines = [
            "overlay=\(mode)",
            "nodes=\(page?.nodeCount ?? -1)",
            "message=\(message.replacingOccurrences(of: "\n", with: " / "))",
        ]
        try? (lines.joined(separator: "\n") + "\n").write(
            to: URL(fileURLWithPath: path),
            atomically: true,
            encoding: .utf8
        )
        NSApp.terminate(nil)
    }

    /// ADR 0010: cross-site iframes run in their own renderer process once the
    /// shell installs a frame loader. The in-process engine has no second
    /// process to put them in, so isolation only applies to the out-of-process
    /// backend; without it a frame of another site stays in the parent's
    /// renderer, as before.
    private func isolateFrames(in tab: ShellTab) {
        guard tab.page.isRemote else { return }
        if !tab.page.setFrameIsolation(true) {
            NSLog("frame isolation unavailable: \(SFResult.lastError() ?? "unknown")")
        }
    }

    /// Put what the page shows — or is about to show — into the bar, unless the
    /// user is typing there: a load that ends mid-typing must not eat their
    /// text. Every display update goes through here, so a waiting address
    /// survives a tab switch or another tab's load.
    private func refreshAddress() {
        guard addressBar.currentEditor() == nil else { return }
        addressBar.stringValue = addressShown
    }

    /// Leaving the bar abandons what was typed — Return submits it instead (the
    /// cell sends the action) — so the field goes back to the URL on screen.
    /// Written directly: the field editor is still attached while editing ends,
    /// so `refreshAddress` would take the user for a typist and stay out.
    func controlTextDidEndEditing(_ notification: Notification) {
        let movement = notification.userInfo?["NSTextMovement"] as? Int
        guard movement != NSTextMovement.return.rawValue else { return }
        addressBar.stringValue = addressShown
    }

    /// The URL the bar shows when nobody is typing. An address waiting for a
    /// load counts until that load starts: it is where the page is about to go,
    /// so the bar must not fall back to the page it is leaving.
    private var addressShown: String {
        if case .address(let url)? = pendingNavigation { return url }
        return activeTab?.url ?? ""
    }

    /// Load a URL in the active tab; the bar follows through `refreshAddress`
    /// (which keeps a waiting address, so this is not necessarily the URL the
    /// bar ends up showing). A failure can be retried with this same request.
    private func load(_ url: String, referrerPolicy: String? = nil) {
        guard let tab = activeTab else { return }
        tab.url = url
        refreshAddress()
        let page = tab.page
        page.setColorScheme(dark: Self.prefersDark)
        performLoad(
            "Loading \(url)…",
            { done in
                // The engine's file loader takes a path, not a URL.
                if let path = Self.filePath(url) {
                    page.loadFileAsync(path, completion: done)
                } else {
                    page.loadURLAsync(url, referrerPolicy: referrerPolicy, completion: done)
                }
            },
            retry: { [weak self] in self?.load(url, referrerPolicy: referrerPolicy) }
        )
    }

    /// The system theme as `prefers-color-scheme` sees it.
    private static var prefersDark: Bool {
        NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    /// Re-apply the system theme after it changed, then show the pixels the new
    /// scheme painted. The page keeps its state: only its styles change.
    private func applyColorScheme() {
        guard !loading, let page = activeTab?.page else { return }
        page.setColorScheme(dark: Self.prefersDark)
        presentCurrentFrame()
    }

    /// The filesystem path behind a `file:` URL; nil for any other URL.
    private static func filePath(_ url: String) -> String? {
        guard let parsed = URL(string: url), parsed.isFileURL else { return nil }
        return parsed.path
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        // Make the page surface first responder so it receives key events.
        view.window?.makeFirstResponder(contentView)
        // The title may already have arrived while the view was off screen.
        view.window?.title = currentTitle
    }

    private func handleKey(_ event: NSEvent) {
        guard let page else { return }
        // The page owns the keyboard: a click on a text control focuses it, and
        // the engine edits the control and repaints. What the page does not take,
        // the shell does nothing with — no second, page-specific input path.
        if let key = ShellInput.engineKey(keyCode: event.keyCode, characters: event.characters),
           page.key(key) {
            presentCurrentFrame()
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

    /// Wake twice a second and listen for a renderer that died while nobody was
    /// touching the page.
    ///
    /// Every other way the shell learns a renderer is gone is an input: a
    /// click, a scroll, a key, a reload — each one pumps the engine, and the
    /// pump is what reads the pipe and the child's exit status. A tab the user
    /// is reading produces none of those, so before this check a dead renderer
    /// sat behind a live-looking page until the next event. A dispatch timer on
    /// the main queue is the cheapest thing that fires without a window event;
    /// the work it schedules is one non-blocking FFI pass per open tab, with no
    /// layout and no frame.
    private func startIdleChecks() {
        guard idleTimer == nil else { return }
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.schedule(
            deadline: .now() + Self.idleCheckInterval,
            repeating: Self.idleCheckInterval,
            leeway: .milliseconds(100)
        )
        timer.setEventHandler { [weak self] in self?.checkIdleRenderers() }
        timer.resume()
        idleTimer = timer
    }

    /// Ask every open tab's renderer whether it is still there. A load already
    /// pumps the engine, so it is left alone.
    ///
    /// Every tab is asked, because tabs of one site share a process and each
    /// tab's own session has to learn the death for its reason to be there when
    /// the tab is shown. Only the tab on screen owns the status line, so only
    /// its news is redrawn; `pollIdle` never waits, so a busy engine costs a
    /// skipped beat rather than a frozen window.
    private func checkIdleRenderers() {
        guard !loading, let active = activeTab else { return }
        for tab in tabs where tab !== active {
            tab.page.pollIdle()
        }
        if active.page.pollIdle() { updateStatus() }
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
        presentCurrentFrame()
        // After the frame, so the dump carries the title this frame produced.
        if ProcessInfo.processInfo.environment["SF_DUMP"] != nil, page.displayItems >= 0 {
            let dump = "viewport=\(w)x\(h) display_items=\(page.displayItems) nodes=\(page.nodeCount) title=\(currentTitle)\n" + (page.textRunsJSON() ?? "")
            try? dump.write(to: URL(fileURLWithPath: "/tmp/sf_dump.txt"), atomically: true, encoding: .utf8)
        }
    }

    /// Keep the caption — window and tab strip — on the document's title.
    ///
    /// A page can retitle itself at any time (a client-side router does it on
    /// every navigation), so every presented frame re-reads it.
    private func refreshTitle() {
        guard let tab = activeTab else { return }
        tab.title = tab.page.title
        let title = tab.caption
        guard title != currentTitle else { return }
        currentTitle = title
        view.window?.title = title
        rebuildTabStrip()
    }

    /// Blit the engine's current frame without re-running style or layout.
    private func presentCurrentFrame() {
        guard let page, !loading else { return }
        refreshTitle()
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

    // MARK: - Layout

    private func buildToolbar() {
        addressBar.placeholderString = "Search or enter address"
        addressBar.bezelStyle = .roundedBezel
        addressBar.target = self
        addressBar.action = #selector(goPressed)
        addressBar.delegate = self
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

        newTabButton.target = self
        newTabButton.action = #selector(newTab)
        newTabButton.bezelStyle = .rounded
        newTabButton.controlSize = .small
        newTabButton.translatesAutoresizingMaskIntoConstraints = false

        // The strip scrolls sideways once the tabs no longer fit the window.
        tabStrip.orientation = .horizontal
        tabStrip.spacing = 4
        tabStrip.translatesAutoresizingMaskIntoConstraints = true
        tabScroll.hasHorizontalScroller = true
        tabScroll.autohidesScrollers = true
        tabScroll.scrollerStyle = .overlay
        tabScroll.drawsBackground = false
        tabScroll.verticalScrollElasticity = .none
        tabScroll.documentView = tabStrip
        tabScroll.translatesAutoresizingMaskIntoConstraints = false

        let toolbar = NSStackView(views: [backButton, forwardButton, reloadButton, addressBar, goButton])
        toolbar.orientation = .horizontal
        toolbar.spacing = 8
        toolbar.translatesAutoresizingMaskIntoConstraints = false

        view.addSubview(tabScroll)
        view.addSubview(toolbar)
        view.addSubview(statusLabel)

        NSLayoutConstraint.activate([
            tabScroll.topAnchor.constraint(equalTo: view.topAnchor, constant: 8),
            tabScroll.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 12),
            tabScroll.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -12),
            tabScroll.heightAnchor.constraint(equalToConstant: 44),
            newTabButton.widthAnchor.constraint(equalToConstant: 26),

            toolbar.topAnchor.constraint(equalTo: tabScroll.bottomAnchor, constant: 6),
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

        // Clicks hit-test the engine's layout and follow links; a middle click
        // opens a link in a new tab without touching the page.
        let gr = NSClickGestureRecognizer(target: self, action: #selector(contentClicked(_:)))
        contentView.addGestureRecognizer(gr)
        let middle = NSClickGestureRecognizer(
            target: self,
            action: #selector(contentMiddleClicked(_:))
        )
        middle.buttonMask = 1 << 2
        contentView.addGestureRecognizer(middle)
        contentView.onMouseExit = { [weak self] in self?.pointerExited() }

        // The system switched between light and dark: the page follows.
        contentView.onAppearanceChange = { [weak self] in self?.applyColorScheme() }

        // Scroll wheel -> engine scroll offset (the engine renders a
        // viewport-sized buffer; we translate the page by the scroll offset).
        contentView.onScroll = { [weak self] event in self?.handleScroll(event) }

        // Pointer moves drive `:hover`; the engine repaints only when the
        // element under the pointer changes.
        contentView.onMouseMove = { [weak self] point in self?.handleMouseMove(point) }

        // Keys go to whatever the page focused, through the engine.
        contentView.onKey = { [weak self] event in self?.handleKey(event) }

        NSLayoutConstraint.activate([
            contentView.topAnchor.constraint(equalTo: statusLabel.bottomAnchor, constant: 8),
            contentView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            contentView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            contentView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])

        // Above the page: the spinner while a load runs, the error and its retry
        // button when one fails.
        overlay.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(overlay)
        NSLayoutConstraint.activate([
            overlay.topAnchor.constraint(equalTo: contentView.topAnchor),
            overlay.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            overlay.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            overlay.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
        ])
    }

    // MARK: - Input

    @objc private func contentClicked(_ gr: NSClickGestureRecognizer) {
        // ⌘-click opens a link beside the page instead of following it here.
        let newTab = NSApp.currentEvent?.modifierFlags.contains(.command) ?? false
        clickPage(at: gr.location(in: contentView), newTab: newTab)
    }

    @objc private func contentMiddleClicked(_ gr: NSClickGestureRecognizer) {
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

    private func movePointer(to p: NSPoint) {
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
    private func follow(linkAtX x: Float, y: Float) {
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
    private func openInNewTab(_ navigation: Page.ClickNavigation) {
        addTab(
            loading: navigation.url,
            referrerPolicy: navigation.referrerPolicy,
            at: tabs.count
        )
    }

    private func handleScroll(_ event: NSEvent) {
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

    // MARK: - Actions

    /// ◀ (⇧⌘[).
    @objc func backPressed() { request(.back) }

    /// ▶ (⇧⌘]).
    @objc func forwardPressed() { request(.forward) }

    /// Reload the current history entry in place (⌘R, or the toolbar button).
    @objc func reloadPressed() { request(.reload) }

    private func run(_ command: PendingNavigation) {
        switch command {
        case .address(let url):
            load(url)
        case .reload:
            guard let page else { return }
            performLoad(
                "Reloading…",
                { done in page.reloadAsync(completion: done) },
                retry: { [weak self] in self?.reloadPressed() }
            )
        case .back:
            guard let page else { return }
            performLoad("Going back…", { done in page.goBackAsync { done($0 ? nil : "no history") } })
        case .forward:
            guard let page else { return }
            performLoad(
                "Going forward…",
                { done in page.goForwardAsync { done($0 ? nil : "no history") } }
            )
        }
    }

    /// A navigation request: run it now, or keep it for when the load ends.
    /// Only the destination matters, so the last one replaces the others.
    private func request(_ command: PendingNavigation) {
        guard !loading else {
            pendingNavigation = command
            refreshStatus()
            return
        }
        run(command)
    }

    /// ⌘L: put the keyboard in the address bar with its text selected.
    @objc func focusAddressBar() {
        view.window?.makeFirstResponder(addressBar)
        addressBar.selectText(nil)
    }

    @objc private func goPressed() {
        go(to: addressBar.stringValue)
    }

    /// What the address bar accepts: a URL or a search. A request made during a
    /// load waits for it to end instead of being dropped.
    func go(to text: String) {
        guard let action = AddressBar.action(for: text) else { return }
        let url: String
        switch action {
        case .navigate(let target):
            url = target
        case .search(let query):
            url = AddressBar.searchURL(for: query)
        }
        // This text came from the bar, so writing it back cannot lose a typing
        // session; it is what shows the normalised URL.
        addressBar.stringValue = url
        request(.address(url))
    }

    // MARK: - Bookmarks

    /// The address of the page on screen, or nil when there is nothing loaded
    /// yet: a bookmark needs somewhere to point.
    var currentPageURL: String? {
        guard let url = page?.currentURL(), !url.isEmpty else { return nil }
        return url
    }

    /// ⌘D: save the page on screen. The store writes the file first, so a
    /// failure leaves the list unchanged and is reported on the status line.
    @objc func addBookmark(_ sender: Any?) {
        guard let url = currentPageURL else { return }
        let title = page?.title ?? ""
        do {
            let bookmark = try bookmarks.add(title: title, url: url)
            refreshBookmarksMenu()
            setStatus("Signet ajouté : \(bookmark.title)")
        } catch {
            setStatus("Signet non enregistré : \(error.localizedDescription)")
        }
    }

    /// A Signets entry: load it in the active tab, like any other navigation.
    @objc func openBookmark(_ sender: NSMenuItem) {
        guard let bookmark = bookmarks.bookmarks.first(where: { $0.id == sender.tag }) else {
            return
        }
        go(to: bookmark.url)
    }

    /// Remove the bookmark that points at the page on screen, if there is one.
    @objc func removeBookmarkForCurrentPage(_ sender: Any?) {
        guard let url = currentPageURL,
              let bookmark = bookmarks.bookmark(forURL: url)
        else { return }
        do {
            try bookmarks.remove(id: bookmark.id)
            refreshBookmarksMenu()
            setStatus("Signet supprimé : \(bookmark.title)")
        } catch {
            setStatus("Signet non supprimé : \(error.localizedDescription)")
        }
    }

    /// Rebuild the Signets submenu from the store. AppKit state only: the page
    /// is not touched and nothing renders here.
    func refreshBookmarksMenu() {
        let items = bookmarks.bookmarks.map {
            AppMainMenu.BookmarkItem(id: $0.id, title: $0.title, url: $0.url)
        }
        guard let main = NSApp?.mainMenu,
              let entry = main.items.first(where: { $0.title == "Signets" })
        else { return }
        entry.submenu = AppMainMenu.bookmarksMenu(items)
    }

    // Menu items target the responder chain; re-validation keeps Back and
    // Forward greyed out exactly when the engine has nowhere to go, and the
    // bookmark commands greyed out when there is no page to bookmark.
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        if menuItem.action == #selector(backPressed) {
            return page?.canGoBack() ?? false
        }
        if menuItem.action == #selector(forwardPressed) {
            return page?.canGoForward() ?? false
        }
        if menuItem.action == #selector(reloadPressed) {
            return page != nil
        }
        if menuItem.action == #selector(addBookmark(_:)) {
            return currentPageURL != nil
        }
        if menuItem.action == #selector(removeBookmarkForCurrentPage(_:)) {
            guard let url = currentPageURL else { return false }
            return bookmarks.bookmark(forURL: url) != nil
        }
        if menuItem.action == #selector(openBookmark(_:)) {
            return true
        }
        return true
    }

    private func updateStatus() {
        guard let tab = activeTab else {
            setStatus("No page")
            return
        }
        let page = tab.page
        let base: String
        if let crash = page.crashReason() {
            base = Self.crashStatus(crash)
        } else if let failure = tab.failure {
            base = "Load failed: \(failure.message)"
        } else {
            let state = page.state()?.rawValue ?? "unknown"
            base = "State: \(state)  ·  Nodes: \(page.nodeCount)  ·  Items: \(page.displayItems)  ·  Tabs: \(tabs.count)  ·  M10"
        }
        setStatus(base)
        backButton.isEnabled = page.canGoBack()
        forwardButton.isEnabled = page.canGoForward()
    }

    /// The status line for a page whose renderer was killed: the reason the
    /// browser enforced is the useful part, so it is shown, not hidden.
    static func crashStatus(_ reason: String) -> String {
        "Renderer stopped: \(reason)"
    }


    /// Put `text` on the line as the state of the page or the load; what the
    /// load holds back is added on top of it.
    private func setStatus(_ text: String) {
        statusText = text
        refreshStatus()
    }

    /// Put `currentStatus` on screen.
    private func refreshStatus() {
        statusLabel.stringValue = currentStatus
    }

    /// What a load is holding back, in the order it will run, or nil when nothing
    /// waits. A hover is left out: it is ambient, and a pointer crossing the page
    /// during a load would keep the line moving for no one's benefit.
    private var pendingSummary: String? {
        var parts: [String] = []
        if pendingSelection != nil { parts.append("tab click") }
        parts += pendingTabCommands.map(\.name)
        if let navigation = pendingNavigation { parts.append(navigation.name) }
        if pendingWheel != nil { parts.append("scroll") }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }
}
