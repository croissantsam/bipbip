// BrowserViewController+Chrome.swift — the chrome around the page: the tab
// strip, the toolbar, the status line and the menu commands.
//
// The chrome is SwiftUI (`ChromeView`): everything here publishes what the page
// and the tabs are doing into `ChromeModel` and answers the commands the view
// sends back. No engine logic lives in the view, and no view state lives here.
//
// Split out of `BrowserViewController.swift` so that file stays under the
// size limit (`AGENTS.md` rule 6).

import AppKit
import SwiftUI

extension BrowserViewController {
    // MARK: - Layout

    /// Put the SwiftUI chrome in the window. The page surface is an AppKit view
    /// the controller owns; the chrome hosts it (`PageSurfaceRepresentable`).
    func installChrome() {
        installSurface()
        chrome.controller = self
        chrome.surface = contentView
        let hosting = NSHostingView(rootView: ChromeView(model: chrome))
        hosting.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.topAnchor.constraint(equalTo: view.topAnchor),
            hosting.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            hosting.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        hostingView = hosting
    }

    /// Wire the page surface's own callbacks and gestures. The surface is an
    /// `NSView`: SwiftUI hosts it but cannot draw its pixels or take its input.
    func installSurface() {
        contentView.wantsLayer = true
        contentView.layer?.backgroundColor = NSColor.textBackgroundColor.cgColor

        // Clicks hit-test the engine's layout and follow links; a middle click
        // opens a link in a new tab without touching the page.
        let click = NSClickGestureRecognizer(target: self, action: #selector(contentClicked(_:)))
        contentView.addGestureRecognizer(click)
        let middle = NSClickGestureRecognizer(
            target: self,
            action: #selector(contentMiddleClicked(_:))
        )
        middle.buttonMask = 1 << 2
        contentView.addGestureRecognizer(middle)
        // Dragging over text selects a range. A pan starts only after the
        // pointer moved, so a click still places a caret and follows a link.
        let drag = NSPanGestureRecognizer(
            target: self,
            action: #selector(contentDraggedText(_:))
        )
        // A pan holds the view's own mouse events back by default. The page has
        // no mouse handler of its own today, but a handler added later must not
        // silently stop receiving clicks, so nothing waits here.
        drag.delaysPrimaryMouseButtonEvents = false
        contentView.addGestureRecognizer(drag)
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

        // Text an input method produced arrives as a commit; the candidate it
        // is still composing arrives first as marked text. Both reach the
        // engine, which writes them at the caret.
        contentView.onInsertText = { [weak self] text in self?.insertTypedText(text) }
        contentView.onComposition = { [weak self] text, commit in
            self?.composeText(text, commit: commit)
        }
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

    /// ⌘L: put the keyboard in the address bar with its text selected. Once the
    /// load ends the controller asks again, so a queue never eats the press.
    @objc func focusAddressBar() {
        chrome.addressFocusRequest += 1
    }

    /// The toolbar's Go, and Return in the field.
    @objc func goPressed() {
        submitAddress()
    }

    /// Return in the address field: open what it holds.
    func submitAddress() {
        go(to: chrome.addressDraft)
    }

    /// The field took or lost the keyboard. Losing it without submitting drops
    /// what was typed: the bar goes back to the URL on screen.
    func addressEditingChanged(_ editing: Bool) {
        chrome.addressEditing = editing
        guard !editing else { return }
        refreshAddress()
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
        chrome.addressDraft = url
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
        chrome.historyEntries = history.entries
        chrome.historyQuery = ""
        applyHistoryFilter()
        chrome.sheet = .history
    }

    /// Re-run the sheet's filter against what the store holds. The search looks
    /// at the title and the address, and is the list's own rule (`HistoryList`).
    func applyHistoryFilter() {
        chrome.historyRows = HistoryList.rows(
            from: chrome.historyEntries,
            matching: chrome.historyQuery
        )
    }

    /// A row was chosen: load its address in the active tab, as typing it would.
    func openHistoryEntry(_ url: String) {
        closeSheet()
        go(to: url)
    }

    /// Forget every visit. A write failure is reported on the status line and
    /// leaves the list as it was.
    func clearHistory() {
        do {
            try history.clear()
            chrome.historyEntries = []
            applyHistoryFilter()
            setStatus("Historique effacé")
        } catch {
            setStatus("Historique non effacé : \(error.localizedDescription)")
        }
    }

    /// ⌥⌘L: the downloads sheet, with every file this session saved.
    @objc func showDownloads(_ sender: Any?) {
        syncDownloads()
        chrome.sheet = .downloads
    }

    /// ⌥⌘S: save the page on screen into the Downloads folder.
    @objc func downloadCurrentPage(_ sender: Any?) {
        guard let url = currentPageURL else { return }
        startDownload(url: url)
        setStatus("Téléchargement de \(url)…")
    }

    /// Put what this session saved in front of the sheet.
    func syncDownloads() {
        chrome.downloads = downloads
    }

    /// Close the sheet that is up, if any.
    func closeSheet() {
        chrome.sheet = nil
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
        setStatus(clockFailure.map { "Frame clock stopped: \($0)  ·  \(base)" } ?? base)
        chrome.canGoBack = page.canGoBack()
        chrome.canGoForward = page.canGoForward()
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
        chrome.status = currentStatus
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
        chrome.findOpen = true
        chrome.findFocusRequest += 1
        runFind(chrome.findQuery)
    }

    /// Escape, or ✕: put the page back and leave the keyboard on it.
    @objc func hideFindBar() {
        chrome.findOpen = false
        chrome.findHighlight = nil
        chrome.findSummary = ""
        chrome.findHasMatches = false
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
            if chrome.findOpen { runFind(chrome.findQuery) }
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
            chrome.findSummary = ""
            chrome.findHasMatches = false
            chrome.findHighlight = nil
            return
        }
        let results = FindResults.parse(page.findJSON(query))
        findResults = results
        chrome.findSummary = results?.summary ?? ""
        chrome.findHasMatches = !(results?.isEmpty ?? true)
        guard let results else {
            chrome.findHighlight = nil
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
        // The engine's box is unflipped (y from the bottom); the SwiftUI page
        // area has y from the top, so the box is turned over here.
        chrome.findHighlight = results.highlightRect(in: surface, scrollY: scrollY).map {
            CGRect(
                x: $0.minX,
                y: surface.height - $0.maxY,
                width: $0.width,
                height: $0.height
            )
        }
        chrome.findSummary = results.summary
        chrome.findHasMatches = !results.isEmpty
    }
}
