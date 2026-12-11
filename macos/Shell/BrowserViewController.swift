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
    enum TabCommand {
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

    let engine: Engine
    /// The document a new tab opens.
    let home: String
    /// The bookmark list the Signets menu shows; the store is the persistent
    /// one, and every write of it happens on a menu action, never in a frame.
    let bookmarks: BookmarksStore
    /// The visit list the history sheet shows. A visit is recorded when a load
    /// settles, never per frame.
    let history: HistoryStore

    /// Every tab, in strip order; the active one is what the chrome shows.
    var tabs: [ShellTab] = []
    var activeIndex = 0
    /// Tabs closed this session, most recent last, so ⇧⌘T can bring one back.
    struct ClosedTab {
        let url: String
        /// Where it sat, so reopening puts it back among its neighbours.
        let index: Int
    }
    var closedTabs: [ClosedTab] = []
    var activeTab: ShellTab? {
        tabs.indices.contains(activeIndex) ? tabs[activeIndex] : nil
    }
    /// The active tab's page: the one the surface renders and the engine reads.
    var page: Page? { activeTab?.page }

    /// The caption the window shows: the active tab's title, or a fallback.
    var currentTitle = WindowTitle.fallback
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
    var statusText = "Ready"
    /// The link under the pointer, shown in place of the page state as a
    /// browser does; nil when the pointer is not on a link.
    var hoverURL: String?
    /// The URL the address bar shows.
    var currentAddress: String { addressBar.stringValue }

    let addressBar = NSTextField()
    let goButton = NSButton(title: "Go", target: nil, action: nil)
    let backButton = NSButton(title: "◀", target: nil, action: nil)
    let forwardButton = NSButton(title: "▶", target: nil, action: nil)
    let reloadButton = NSButton(title: "⟳", target: nil, action: nil)
    let statusLabel = NSTextField(labelWithString: "Ready")
    let tabScroll = NSScrollView()
    let tabStrip = NSStackView()
    /// The tab commands that arrived while a load owned the engine, in order;
    /// ⌘T and ⌘W are never lost, they run when the load ends.
    var pendingTabCommands: [TabCommand] = []
    /// The tab the user last clicked during a load: only where to end up
    /// matters, so clicks replace each other instead of stacking.
    var pendingSelection: Int?
    /// What navigation asked for during a load (an address, ⟳, ◀, ▶); the last
    /// one wins for the same reason. It runs once the tabs have settled.
    var pendingNavigation: PendingNavigation?
    /// Where the pointer last was and how far the wheel turned during a load.
    /// A pointer position is a state, so the last one wins; a scroll is a
    /// displacement, so its deltas add up.
    var pendingPointer: NSPoint?
    var pendingWheel: (dy: CGFloat, point: NSPoint)?

    enum PendingNavigation {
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
    final class TabItemView: NSStackView {
        var tabIndex = 0
    }
    let newTabButton = NSButton(title: "+", target: nil, action: nil)
    let contentView = PageSurfaceView(frame: .zero)
    /// The window's display link (ADR 0055 D1). One per window, not one timer
    /// per page: it answers the display's real period.
    var frameClock: FrameClock?
    /// What the page last heard about being on screen, so the shell calls
    /// `setVisible` only when the answer changes.
    var pageWasVisible: Bool?
    /// Why the display link is not running, when it failed to start. A link that
    /// dies silently leaves every animation frozen with no other symptom.
    var clockFailure: String?
    /// Whether the smoke report is already waiting to be written.
    var smokeScheduled = false
    /// The idle check: a tab nobody is touching still has a renderer, and one
    /// that dies while the user reads must show up on the status line without a
    /// click or a reload. One non-blocking pass per tab, twice a second.
    var idleTimer: DispatchSourceTimer?
    /// How often an idle tab checks that its renderer is alive: slow enough to
    /// disappear in CPU time, fast enough that a crash is visible while the
    /// user is still looking at the page.
    static let idleCheckInterval: TimeInterval = 0.5
    var lastViewportSize = CGSize.zero
    var lastScale: CGFloat = 0
    var lastScrollAt = Date.distantPast
    /// True while a load runs off the main thread; the page must not be touched
    /// (or presented) during that window, so tabs cannot change either.
    var loading = false
    /// The surface shown while a load runs and when it fails. Its retry button
    /// carries the current load's request, so there is no second copy of it.
    lazy var overlay = LoadOverlayView()
    /// The find bar over the page, created when ⌘F first asks for it.
    lazy var findBar = FindBar(frame: .zero)
    /// The box drawn over the active match; it takes no input.
    lazy var findHighlight = FindHighlightView(frame: .zero)
    /// The search the bar is showing, and which of its matches is current.
    var findResults: FindResults?
    /// The engine's accessibility tree as last read. Kept so a redraw does not
    /// re-run the page's layout for it: the tree costs one layout pass, and a
    /// scroll only moves the frames it already holds.
    var accessibilityTree: AccessibilityNode?
    /// The downloads this session started, newest last. The sheet shows them.
    var downloads: [DownloadItem] = []
    /// The history sheet, created when the menu first asks for it.
    lazy var historySheet = HistorySheet()
    /// The downloads sheet, created when the menu first asks for it.
    lazy var downloadsSheet = DownloadsSheet()

    /// The document a new tab opens when nothing else names one.
    static let homeURL = "https://browserbench.org/Speedometer3.1/"

    init(
        engine: Engine,
        home: String = BrowserViewController.homeURL,
        bookmarks: BookmarksStore = BookmarksStore(),
        history: HistoryStore = HistoryStore()
    ) {
        self.engine = engine
        self.home = home
        self.bookmarks = bookmarks
        self.history = history
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        return nil
    }

    deinit {
        idleTimer?.cancel()
        frameClock?.stop()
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
    func addTab(loading url: String, referrerPolicy: String?, at index: Int) {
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
    @objc func closeTabButton(_ sender: NSButton) {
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

    func reopenLastClosedTab() {
        guard let closed = closedTabs.popLast() else { return }
        addTab(loading: closed.url, referrerPolicy: nil, at: closed.index)
    }

    func run(_ command: TabCommand) {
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
    func request(_ command: TabCommand) {
        guard !loading else {
            pendingTabCommands.append(command)
            refreshStatus()
            return
        }
        run(command)
    }

    /// Close `tab` and show its neighbour. The last one closes the window
    /// instead; what closes is remembered for ⇧⌘T.
    func close(_ tab: ShellTab) {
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
    func runPendingRequests() {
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
    func replayPendingInput() {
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

    func showTab(at index: Int) {
        activeIndex = index
        showActiveTab()
        view.window?.makeFirstResponder(contentView)
    }

    @objc func selectTabButton(_ sender: NSButton) {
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
    func cycleTab(by delta: Int) {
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
    func showActiveTab() {
        lastViewportSize = .zero
        hoverURL = nil
        refreshAddress()
        rebuildTabStrip()
        renderCurrentPage()
        // The tree belongs to the document the tab shows, so a switch re-reads it.
        refreshAccessibility()
        updateStatus()
        if let tab = activeTab { showOverlay(for: tab) }
        revealActiveTab()
    }

    /// Scroll the strip so the active tab is fully visible: a tab opened at the
    /// end can sit past the right edge.
    func revealActiveTab() {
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
    func showOverlay(for tab: ShellTab) {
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

    func rebuildTabStrip() {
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
    func tabItem(_ tab: ShellTab, index: Int) -> TabItemView {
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
    func layoutTabStrip() {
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
    func performLoad(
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
            self.recordHistoryVisit(url: tab.url, title: tab.page.title)
            self.refreshAddress()
            // The new document may have a new viewport requirement.
            self.lastViewportSize = .zero
            // The load painted its first frame; this call only copies it.
            self.renderCurrentPage(paint: false)
            self.refreshAccessibility()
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
    static let smokeReportPath = ProcessInfo.processInfo.environment["SF_SMOKE"]

    func reportSmoke() {
        guard let path = Self.smokeReportPath, !smokeScheduled else { return }
        smokeScheduled = true
        // A frame count only means something after the display link has run, so
        // the report waits a second and then says what the clock really did: a
        // link that never ticked is not a link that drew.
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) { [weak self] in
            guard let self else { return }
            let mode: String
            var message = ""
            switch self.overlay.mode {
            case .loading: mode = "loading"
            case .failure(let text, _): mode = "failure"; message = text
            case nil: mode = "none"
            }
            let clock = self.frameClock
            let lines = [
                "overlay=\(mode)",
                "nodes=\(self.page?.nodeCount ?? -1)",
                "clock=\(clock?.isRunning == true ? "running" : "stopped")",
                "ticks=\(clock?.ticks ?? -1)",
                "frames=\(clock?.framesDrawn ?? -1)",
                "clockError=\(clock?.startError ?? "")",
                "message=\(message.replacingOccurrences(of: "\n", with: " / "))",
            ]
            try? (lines.joined(separator: "\n") + "\n").write(
                to: URL(fileURLWithPath: path),
                atomically: true,
                encoding: .utf8
            )
            NSApp.terminate(nil)
        }
    }

    /// ADR 0010: cross-site iframes run in their own renderer process once the
    /// shell installs a frame loader. The in-process engine has no second
    /// process to put them in, so isolation only applies to the out-of-process
    /// backend; without it a frame of another site stays in the parent's
    /// renderer, as before.
    func isolateFrames(in tab: ShellTab) {
        guard tab.page.isRemote else { return }
        if !tab.page.setFrameIsolation(true) {
            NSLog("frame isolation unavailable: \(SFResult.lastError() ?? "unknown")")
        }
    }

    /// Put what the page shows — or is about to show — into the bar, unless the
    /// user is typing there: a load that ends mid-typing must not eat their
    /// text. Every display update goes through here, so a waiting address
    /// survives a tab switch or another tab's load.
    func refreshAddress() {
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
    var addressShown: String {
        if case .address(let url)? = pendingNavigation { return url }
        return activeTab?.url ?? ""
    }

    /// Load a URL in the active tab; the bar follows through `refreshAddress`
    /// (which keeps a waiting address, so this is not necessarily the URL the
    /// bar ends up showing). A failure can be retried with this same request.
    func load(_ url: String, referrerPolicy: String? = nil) {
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
    static var prefersDark: Bool {
        NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    /// Rebuild the surface's accessibility children from the engine's tree.
    ///
    /// The engine recomputes style and layout to build the tree, so this runs
    /// when the document or the tab changes, not per frame.
    func refreshAccessibility() {
        guard let page, !loading else { return }
        accessibilityTree = AccessibilityNode.parse(page.accessibilityJSON())
        presentAccessibilityAtCurrentScroll()
    }

    /// Move the exposed frames to where the page is now scrolled.
    ///
    /// The tree is unchanged by a scroll — the elements are the same elements —
    /// so only the offset moves. This is the cheap half of
    /// `refreshAccessibility`, and it is what keeps VoiceOver's boxes on the
    /// text after the reader scrolls instead of leaving them a screenful behind.
    func presentAccessibilityAtCurrentScroll() {
        guard let page, !loading else { return }
        contentView.presentAccessibility(accessibilityTree, scrollY: CGFloat(page.scrollY))
    }

    /// Record the visit a load settled on. A page with no address is not a
    /// visit; a write failure is reported on the status line and never stops the
    /// page from showing.
    func recordHistoryVisit(url: String, title: String) {
        guard !url.isEmpty else { return }
        do {
            try history.record(url: url, title: title)
        } catch {
            statusText = "History not saved: \(error.localizedDescription)"
        }
    }

    /// Where a download lands: the user's Downloads folder, or the home
    /// directory's when the system names none.
    static var downloadsDirectory: URL {
        FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory())
                .appendingPathComponent("Downloads", isDirectory: true)
    }

    /// Save `url` into the Downloads folder and show it in the downloads sheet.
    ///
    /// The engine's download is synchronous and holds the engine's own thread
    /// while it runs, so it runs on a background queue: the window stays
    /// responsive, and an engine call made meanwhile waits behind it. A truly
    /// parallel download needs an engine path of its own; that is reported, not
    /// faked here.
    func startDownload(url: String) {
        let directory = Self.downloadsDirectory
        let target = DownloadList.destination(
            directory: directory,
            filename: DownloadList.filename(for: url)
        ) { FileManager.default.fileExists(atPath: $0.path) }
        let item = DownloadList.item(url: url, path: target)
        downloads.append(item)
        downloadsSheet.show(items: downloads)
        guard let page else {
            updateDownload(item.id, state: .failed("no page to download through"))
            return
        }
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let result = page.download(url: url, to: target.path) { received in
                DispatchQueue.main.async {
                    self?.updateDownload(item.id, state: .running(received))
                }
            }
            DispatchQueue.main.async {
                switch result {
                case .success(let bytes):
                    self?.updateDownload(item.id, state: .finished(bytes))
                case .failure(let failure):
                    self?.updateDownload(item.id, state: .failed(failure.message))
                }
            }
        }
    }

    /// Record one download's new state and redraw its row.
    func updateDownload(_ id: UUID, state: DownloadItem.State) {
        guard let index = downloads.firstIndex(where: { $0.id == id }) else { return }
        downloads[index].state = state
        downloadsSheet.update(downloads[index])
    }

    /// Re-apply the system theme after it changed, then show the pixels the new
    /// scheme painted. The page keeps its state: only its styles change.
    func applyColorScheme() {
        guard !loading, let page = activeTab?.page else { return }
        page.setColorScheme(dark: Self.prefersDark)
        presentCurrentFrame()
    }

    /// The filesystem path behind a `file:` URL; nil for any other URL.
    static func filePath(_ url: String) -> String? {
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

    func handleKey(_ event: NSEvent) {
        // Escape closes the find bar, as it does in every browser; the page gets
        // the key only when no search is open.
        if event.keyCode == 53, !findBar.isHidden {
            hideFindBar()
            return
        }
        guard let page else { return }
        // The page owns the keyboard: a click on a text control focuses it, and
        // the engine edits the control and repaints. What the page does not take,
        // the shell does nothing with — no second, page-specific input path.
        if let key = ShellInput.engineKey(keyCode: event.keyCode, characters: event.characters),
           page.key(key) {
            presentCurrentFrame()
        }
    }

    /// Whether this window gives the user nothing to look at: covered, hidden or
    /// minimised. A page that is off screen is not drawn, and its timers keep
    /// firing at the clock's throttled pace (ADR 0055 D1).
    var isOffScreen: Bool {
        guard let window = view.window else { return true }
        return !window.isVisible || !window.occlusionState.contains(.visible)
    }

    /// Start the window's display link (ADR 0055 D1).
    ///
    /// The page answers whether a frame is worth its tens of milliseconds, and
    /// the clock draws at the display's pace — never a guessed 60 Hz. A full
    /// style + layout pass costs ~35 ms on a real page, so the clock gives the
    /// time back after a slow frame, and skips ticks while the user is scrolling
    /// so input never queues behind a render.
    func startAnimLoop() {
        let clock = frameClock ?? FrameClock()
        frameClock = clock
        clock.isOffScreen = { [weak self] in self?.isOffScreen ?? true }
        clock.pageIsDue = { [weak self] now in
            guard let self, let page = self.page, !self.loading else { return false }
            // The page learns whether it is on screen here: one comparison per
            // tick, and an engine call only when the answer changes.
            let visible = !self.isOffScreen
            if self.pageWasVisible != visible {
                self.pageWasVisible = visible
                page.setVisible(visible)
            }
            // A scroll draws its own frames: a display tick during one would
            // queue a second render behind the user's finger.
            guard Date().timeIntervalSince(self.lastScrollAt) >= 0.2 else { return false }
            return page.frameDue(atMilliseconds: now)
        }
        clock.drawFrame = { [weak self] _ in
            guard let self, self.page != nil else { return }
            // The present paints and copies in one job (ADR 0055 D6).
            self.presentCurrentFrame()
        }
        if !clock.start() {
            // The page cannot animate now, and nothing else would say so: the
            // status line keeps the reason in front of the user.
            clockFailure = clock.startError ?? "unknown"
            updateStatus()
            return
        }
        clockFailure = nil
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
    func startIdleChecks() {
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
    func checkIdleRenderers() {
        guard !loading, let active = activeTab else { return }
        for tab in tabs where tab !== active {
            tab.page.pollIdle()
        }
        if active.page.pollIdle() { updateStatus() }
    }

    /// Push engine pixels to the surface view, sized to the current viewport.
    func renderCurrentPage(paint: Bool = true) {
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
        presentCurrentFrame(paint: paint)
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
    func refreshTitle() {
        guard let tab = activeTab else { return }
        tab.title = tab.page.title
        let title = tab.caption
        guard title != currentTitle else { return }
        currentTitle = title
        view.window?.title = title
        rebuildTabStrip()
    }

    /// Blit the engine's current frame without re-running style or layout.
    /// Show the page's frame, painting first when the caller has not.
    ///
    /// Input calls mutate and stop painting (ADR 0055 D6), so this is where the
    /// frame comes from: one engine job paints, reads the damage and copies it,
    /// so a keystroke runs style and layout once instead of twice. A load has
    /// already painted its first frame, so it asks for `paint: false`.
    func presentCurrentFrame(paint: Bool = true) {
        guard let page, !loading else { return }
        refreshTitle()
        var painted = false
        // One engine job paints, reads the damage and patches the view's buffer:
        // the rects and the pixels are the same frame.
        if contentView.canPatch(width: page.pixelWidth, height: page.pixelHeight) {
            let patched = contentView.presentDamage(
                width: page.pixelWidth,
                height: page.pixelHeight,
                textRunsJSON: page.textRunsJSON()
            ) { dst, stride in
                if paint {
                    painted = true
                    let damage = page.renderDamage(into: dst, stride: stride)
                    return (damage.rects, damage.shift)
                }
                return page.copyDamage(into: dst, stride: stride)
            }
            if patched { return }
        }
        // A full frame, a scroll (the engine rebuilt its canvas, so every row
        // moved), or a view with no frame at this size yet. The whole surface
        // needs a painted frame: the patch above is where input paints.
        if paint && !painted {
            page.render()
        }
        contentView.present(
            width: page.pixelWidth,
            height: page.pixelHeight,
            textRunsJSON: page.textRunsJSON()
        ) { dst, count in
            page.copyPixels(into: dst, capacity: count)
        }
    }

    /// Simulate a click on the page's button (M2 demo of event dispatch).
    @objc func simulateClick() {
        guard let page else { return }
        let nodeId = page.evalNumber("document.getElementById('inc').__nodeId")
        if nodeId > 0 {
            page.dispatch(nodeId: UInt32(nodeId), type: "click")
            renderCurrentPage()
            updateStatus()
        }
    }
}
