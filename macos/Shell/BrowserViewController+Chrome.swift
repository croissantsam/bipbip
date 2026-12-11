// BrowserViewController+Chrome.swift — the chrome around the page: the tab
// strip, the toolbar, the status line and the menu commands.
//
// Split out of `BrowserViewController.swift` so that file stays under the
// 1000-line limit (`AGENTS.md` rule 6). The behaviour is unchanged: these are
// the same methods, in the same class, one file further along.

import AppKit

extension BrowserViewController {
    // MARK: - Layout

    func buildToolbar() {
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

    func buildContent() {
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

        // The find bar and its highlight sit above the page and above the
        // spinner: a search is never hidden by a load.
        findHighlight.translatesAutoresizingMaskIntoConstraints = false
        findHighlight.isHidden = true
        view.addSubview(findHighlight, positioned: .above, relativeTo: overlay)
        findBar.translatesAutoresizingMaskIntoConstraints = false
        findBar.isHidden = true
        view.addSubview(findBar, positioned: .above, relativeTo: overlay)
        NSLayoutConstraint.activate([
            findHighlight.topAnchor.constraint(equalTo: contentView.topAnchor),
            findHighlight.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            findHighlight.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            findHighlight.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            findBar.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 8),
            findBar.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -12),
            findBar.heightAnchor.constraint(equalToConstant: 32),
        ])
        // Preferred, not required: the field inside has a minimum width of its
        // own, so a hard 440 px would be an unsatisfiable pair on a narrow window.
        let findWidth = findBar.widthAnchor.constraint(equalToConstant: 440)
        findWidth.priority = .defaultHigh
        findWidth.isActive = true
        findBar.onQuery = { [weak self] query in self?.runFind(query) }
        findBar.onNext = { [weak self] in self?.findNext() }
        findBar.onPrevious = { [weak self] in self?.findPrevious() }
        findBar.onClose = { [weak self] in self?.hideFindBar() }
    }


    // MARK: - Actions

    /// ◀ (⇧⌘[).
    @objc func backPressed() { request(.back) }

    /// ▶ (⇧⌘]).
    @objc func forwardPressed() { request(.forward) }

    /// Reload the current history entry in place (⌘R, or the toolbar button).
    @objc func reloadPressed() { request(.reload) }

    func run(_ command: PendingNavigation) {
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
    func request(_ command: PendingNavigation) {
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

    @objc func goPressed() {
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

    // MARK: - History and downloads

    /// ⌘Y: the history sheet. The list is read from the store each time, so a
    /// visit recorded a moment ago is on it.
    @objc func showHistory(_ sender: Any?) {
        openHistorySheet()
    }

    func openHistorySheet() {
        historySheet.onOpen = { [weak self] url in
            self?.dismissSheet()
            self?.go(to: url)
        }
        historySheet.onClear = { [weak self] in
            guard let self else { return }
            do {
                try self.history.clear()
                self.historySheet.show(entries: [])
                self.setStatus("Historique effacé")
            } catch {
                self.setStatus("Historique non effacé : \(error.localizedDescription)")
            }
        }
        historySheet.show(entries: history.entries)
        presentSheet(historySheet)
    }

    /// ⌥⌘L: the downloads sheet, with every file this session saved.
    @objc func showDownloads(_ sender: Any?) {
        downloadsSheet.show(items: downloads)
        presentSheet(downloadsSheet)
    }

    /// ⌥⌘S: save the page on screen into the Downloads folder.
    @objc func downloadCurrentPage(_ sender: Any?) {
        guard let url = currentPageURL else { return }
        startDownload(url: url)
        setStatus("Téléchargement de \(url)…")
    }

    /// Put `sheet` over the window. With no window (a test, or before the window
    /// exists) there is nothing to show over, so the sheet is only brought up to
    /// date: its model is the part a test can check.
    func presentSheet(_ sheet: NSViewController) {
        guard let window = view.window, presentedViewControllers?.isEmpty ?? true else { return }
        presentAsSheet(sheet)
        window.makeFirstResponder(sheet.view)
    }

    func dismissSheet() {
        guard let presented = presentedViewControllers?.last else { return }
        dismiss(presented)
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
        if menuItem.action == #selector(downloadCurrentPage(_:)) {
            return currentPageURL != nil
        }
        return true
    }

    func updateStatus() {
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
        // A display link that never started freezes animations with no other
        // symptom, so the failure stays on the line in front of the page state.
        setStatus(clockFailure.map { "Frame clock stopped: \($0)}  ·  \(base)" } ?? base)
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
    func setStatus(_ text: String) {
        statusText = text
        refreshStatus()
    }

    /// Put `currentStatus` on screen.
    func refreshStatus() {
        statusLabel.stringValue = currentStatus
    }

    /// What a load is holding back, in the order it will run, or nil when nothing
    /// waits. A hover is left out: it is ambient, and a pointer crossing the page
    /// during a load would keep the line moving for no one's benefit.
    var pendingSummary: String? {
        var parts: [String] = []
        if pendingSelection != nil { parts.append("tab click") }
        parts += pendingTabCommands.map(\.name)
        if let navigation = pendingNavigation { parts.append(navigation.name) }
        if pendingWheel != nil { parts.append("scroll") }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }

    // MARK: - Find

    /// ⌘F: show the bar over the page and search for what it already holds.
    @objc func showFindBar() {
        guard page != nil else { return }
        findBar.isHidden = false
        findHighlight.isHidden = false
        findBar.focus()
        runFind(findBar.field.stringValue)
    }

    /// Escape, or ✕: put the page back and leave the keyboard on it.
    @objc func hideFindBar() {
        findBar.isHidden = true
        findHighlight.isHidden = true
        findHighlight.highlight = nil
        findResults = nil
        view.window?.makeFirstResponder(contentView)
    }

    /// ⌘G (or ›): the next match, wrapping after the last one.
    @objc func findNext() {
        advanceFind { $0.next() }
    }

    /// ⇧⌘G (or ‹): the previous match, wrapping before the first.
    @objc func findPrevious() {
        advanceFind { $0.previous() }
    }

    private func advanceFind(_ step: (inout FindResults) -> FindMatch?) {
        guard var results = findResults, !results.isEmpty else {
            if !findBar.isHidden { runFind(findBar.field.stringValue) }
            return
        }
        _ = step(&results)
        findResults = results
        presentFind(results)
    }

    /// Ask the engine for the matches of `query` and show the first one.
    ///
    /// The engine searches the text it paints, so a `display: none` box is not
    /// found and a rotated run is marked by its unrotated box. A query that
    /// matches nothing draws no box at all.
    @objc func runFind(_ query: String) {
        guard !loading, let page else { return }
        guard !query.isEmpty else {
            findResults = FindResults(query: "", matches: [])
            findBar.show(findResults)
            findHighlight.highlight = nil
            return
        }
        let results = FindResults.parse(page.findJSON(query))
        findResults = results
        findBar.show(results)
        guard let results else {
            findHighlight.highlight = nil
            return
        }
        presentFind(results)
    }

    /// Mark the current match and bring it on screen, leaving a quarter of a
    /// viewport of context above it.
    private func presentFind(_ results: FindResults) {
        let surface = contentView.bounds.size
        let current = CGFloat(page?.scrollY ?? 0)
        if let target = results.scrollToActive(
            in: surface,
            current: current,
            contentHeight: CGFloat(page?.contentHeight ?? 0)
        ) {
            page?.setScroll(Float(target))
            presentCurrentFrame()
        }
        // Read the offset back: the engine clamps it to the document.
        let scrollY = CGFloat(page?.scrollY ?? 0)
        findHighlight.highlight = results.highlightRect(in: surface, scrollY: scrollY)
        findBar.show(results)
    }
}
