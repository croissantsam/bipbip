// TabsTests.swift — one page per tab.
//
// Each test drives the controller with local files, so no network is involved:
// two documents differ in title and in node count, which is what tells the
// tabs' address, title and state apart.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class TabsTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        TestEngine.inProcess()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-tabs-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    /// A local page with a title and `paragraphs` paragraphs, so two documents
    /// differ in node count as well as in name.
    private func page(_ name: String, title: String, paragraphs: Int = 1) -> URL {
        let url = directory.appendingPathComponent(name)
        let body = (1...paragraphs).map { "<p>\(title) \($0)</p>" }.joined()
        try! "<html><head><title>\(title)</title></head><body>\(body)</body></html>"
            .write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    private func controller(home: URL) -> BrowserViewController {
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let controller = BrowserViewController(
            engine: engine,
            home: home.absoluteString,
            history: temporaryHistoryStore()
        )
        controller.loadViewIfNeeded()
        return controller
    }

    /// A page taller than the test window, one block from top to bottom: a wheel
    /// moves it, and any viewport point is over the block, so `:hover` has
    /// somewhere to land whatever the viewport measures.
    private func tallPage(_ name: String, title: String) -> URL {
        let url = directory.appendingPathComponent(name)
        let html = "<html><head><title>\(title)</title></head>"
            + "<body style=\"margin:0\"><div style=\"height:5000px;background:#eeeeee\"></div></body></html>"
        try! html.write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    /// A window off the screen so the controller lays out its page area: input
    /// and scrolling need a real viewport to hit-test and clamp against.
    private func showWindow(for controller: BrowserViewController) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 600),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.setFrameOrigin(NSPoint(x: -20_000, y: -20_000))
        window.contentViewController = controller
        return window
    }

    private func scrollView(in view: NSView) -> NSScrollView? {
        if let scroll = view as? NSScrollView { return scroll }
        for sub in view.subviews {
            if let found = scrollView(in: sub) { return found }
        }
        return nil
    }

    private func tabButtons(in view: NSView) -> [NSButton] {
        var found: [NSButton] = []
        if let button = view as? NSButton,
           let id = button.identifier?.rawValue, id.hasPrefix("tab-") {
            found.append(button)
        }
        for sub in view.subviews {
            found += tabButtons(in: sub)
        }
        return found
    }

    func testEachTabHasItsOwnPageAndFollowsItsOwnTitle() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two", paragraphs: 4)
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        XCTAssertEqual(controller.tabs.count, 2)
        XCTAssertEqual(controller.activeIndex, 1)
        XCTAssertFalse(
            controller.tabs[0].page === controller.tabs[1].page,
            "a tab owns its own page"
        )
        XCTAssertEqual(controller.tabs[0].title, "One")
        XCTAssertEqual(controller.tabs[1].title, "Two")
        XCTAssertEqual(controller.tabs[1].url, two.absoluteString)

        controller.selectTab(at: 0)
        XCTAssertEqual(controller.currentTitle, "One", "the window follows the tab it shows")
        XCTAssertEqual(controller.tabs[0].url, one.absoluteString)
        XCTAssertTrue(controller.page === controller.tabs[0].page)

        controller.selectTab(at: 1)
        XCTAssertEqual(controller.currentTitle, "Two")
        XCTAssertTrue(controller.page === controller.tabs[1].page)
    }

    func testEachTabKeepsItsOwnState() async {
        let small = page("small.html", title: "Small", paragraphs: 1)
        let big = page("big.html", title: "Big", paragraphs: 6)
        let controller = controller(home: small)
        await Waiting.until { controller.currentTitle == "Small" }

        controller.addTab(loading: big.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Big" }
        let bigStatus = controller.currentStatus

        controller.selectTab(at: 0)
        let smallStatus = controller.currentStatus

        XCTAssertNotEqual(smallStatus, bigStatus, "the status line follows the active tab")
        XCTAssertTrue(
            smallStatus.contains("Nodes: \(controller.tabs[0].page.nodeCount)"),
            smallStatus
        )
        XCTAssertTrue(
            bigStatus.contains("Nodes: \(controller.tabs[1].page.nodeCount)"),
            bigStatus
        )
        XCTAssertNotEqual(
            controller.tabs[0].page.nodeCount,
            controller.tabs[1].page.nodeCount,
            "the two documents really differ"
        )
    }

    func testClosingATabShowsItsNeighbourAndKeepsTheOtherPage() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }
        let firstPage = controller.tabs[0].page

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        controller.closeTab()

        XCTAssertEqual(controller.tabs.count, 1)
        XCTAssertEqual(controller.activeIndex, 0)
        XCTAssertTrue(controller.page === firstPage, "the surviving tab keeps its page")
        XCTAssertEqual(controller.currentTitle, "One")
        XCTAssertEqual(controller.tabs[0].url, one.absoluteString)
    }

    func testClosingTheLastTabKeepsItWhenThereIsNoWindow() async {
        let one = page("one.html", title: "One")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.closeTab()

        XCTAssertEqual(controller.tabs.count, 1, "the last tab closes the window, not itself")
    }

    func testNewTabOpensTheHomePage() async {
        let one = page("one.html", title: "One")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.newTab()
        await Waiting.until { controller.tabs.count == 2 && controller.tabs[1].title == "One" }

        XCTAssertEqual(controller.activeIndex, 1)
        XCTAssertEqual(controller.tabs[1].url, one.absoluteString)
        XCTAssertEqual(controller.currentTitle, "One")
        XCTAssertFalse(controller.tabs[0].page === controller.tabs[1].page)
    }

    func testAFailureStaysWithItsTabWhenAnotherIsShown() async throws {
        let good = page("good.html", title: "Good")
        let missing = directory.appendingPathComponent("missing.html")
        let controller = controller(home: good)
        await Waiting.until { controller.currentTitle == "Good" }

        // A second tab whose page cannot be read.
        controller.addTab(loading: missing.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.tabs[1].failure != nil }
        XCTAssertTrue(controller.overlay.isShowing)

        controller.selectTab(at: 0)
        XCTAssertNil(controller.overlay.mode, "the other tab has no failure to show")
        XCTAssertFalse(controller.currentStatus.hasPrefix("Load failed"))

        controller.selectTab(at: 1)
        guard case .failure(let message, let canRetry)? = controller.overlay.mode else {
            return XCTFail(
                "the failed tab brought its error back, got \(String(describing: controller.overlay.mode))"
            )
        }
        XCTAssertTrue(canRetry)
        XCTAssertTrue(message.contains("missing.html"), message)
        XCTAssertTrue(controller.currentStatus.hasPrefix("Load failed"), controller.currentStatus)
        XCTAssertNil(controller.tabs[0].failure, "the error belongs to the tab that hit it")

        // The retry re-issues that tab's own request, so it recovers in place.
        try "<html><head><title>Recovered</title></head><body><p>ok</p></body></html>"
            .write(to: missing, atomically: true, encoding: .utf8)
        controller.overlay.retryButton.performClick(nil)

        await Waiting.until {
            controller.tabs[1].failure == nil && controller.currentTitle == "Recovered"
        }
        XCTAssertNil(controller.overlay.mode)
        XCTAssertEqual(controller.currentTitle, "Recovered")
        XCTAssertEqual(controller.tabs[1].url, missing.absoluteString)
    }

    func testTheStripScrollsOnceTheTabsNoLongerFit() async throws {
        let title = "A tab title long enough to take up space"
        let one = page("one.html", title: title)
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == title }

        let scroll = try XCTUnwrap(scrollView(in: controller.view))
        XCTAssertTrue(scroll.hasHorizontalScroller, "the strip scrolls by design")

        controller.view.frame = NSRect(x: 0, y: 0, width: 480, height: 800)
        controller.view.layoutSubtreeIfNeeded()
        let narrow = try XCTUnwrap(scroll.documentView).frame.width

        // A tab appears at once but its load owns the engine until it ends, so
        // wait for the overlay to clear before asking for the next one.
        for expected in 2...6 {
            controller.newTab()
            await Waiting.until {
                controller.tabs.count == expected && !controller.overlay.isShowing
            }
        }
        XCTAssertEqual(controller.tabs.count, 6)
        controller.view.layoutSubtreeIfNeeded()

        let wide = try XCTUnwrap(scroll.documentView).frame.width
        XCTAssertGreaterThan(wide, narrow, "every tab makes the strip wider")
        XCTAssertGreaterThan(
            wide,
            scroll.contentSize.width,
            "the strip scrolls instead of clipping what does not fit"
        )
    }

    func testNewTabDuringALoadOpensWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let controller = controller(home: one)

        // The home load owns the engine right now.
        controller.newTab()
        XCTAssertEqual(
            controller.tabs.count,
            1,
            "the request waits for the load instead of being lost"
        )

        await Waiting.until {
            controller.tabs.count == 2 && controller.tabs[1].title == "One"
        }
        XCTAssertEqual(controller.tabs.count, 2)
        XCTAssertEqual(controller.activeIndex, 1)
        XCTAssertEqual(controller.currentTitle, "One")
    }

    func testTwoNewTabsDuringALoadBothOpen() async {
        let one = page("one.html", title: "One")
        let controller = controller(home: one)

        controller.newTab()
        controller.newTab()
        XCTAssertEqual(controller.tabs.count, 1, "both wait for the running load")

        await Waiting.until { controller.tabs.count == 3 }
        XCTAssertEqual(controller.tabs.count, 3, "neither request was dropped")
        XCTAssertEqual(controller.activeIndex, 2)
    }

    func testSelectingATabDuringALoadSwitchesWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        controller.selectTab(at: 0)
        XCTAssertEqual(controller.activeIndex, 1, "the click waits for the load")

        await Waiting.until {
            !controller.overlay.isShowing && controller.activeIndex == 0
        }
        XCTAssertEqual(controller.currentTitle, "One")
        XCTAssertTrue(controller.page === controller.tabs[0].page)
        XCTAssertEqual(controller.tabs[1].title, "Two", "the tab it left finished loading")
    }

    func testAnAddressGivenDuringALoadOpensWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)

        controller.go(to: three.absoluteString)
        XCTAssertEqual(
            controller.tabs[0].url,
            one.absoluteString,
            "the request waits for the load instead of being lost"
        )

        await Waiting.until { controller.currentTitle == "Three" }
        XCTAssertEqual(controller.tabs.count, 1, "the tab that was loading opened it")
        XCTAssertEqual(controller.tabs[0].url, three.absoluteString)
        XCTAssertTrue(controller.page === controller.tabs[0].page)
    }

    /// A click, ⌘T and an address deposited in one load: the click is applied
    /// first, then the new tab (which starts its own load), then the address on
    /// whatever is showing — the new tab, not the one that was clicked.
    func testAClickNewTabAndAddressDuringOneLoadApplyInThatOrder() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let four = page("four.html", title: "Four")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        controller.addTab(loading: three.absoluteString)
        controller.selectTab(at: 0)
        controller.newTab()
        controller.go(to: four.absoluteString)
        XCTAssertEqual(controller.tabs.count, 3, "nothing applies while the load runs")
        XCTAssertEqual(controller.activeIndex, 2)

        await Waiting.until { controller.tabs.count == 4 && controller.currentTitle == "Four" }
        // The new tab ends up showing the address: had the address drained
        // first it would have opened in tab 0, and had the click drained after
        // ⌘T the new tab would have kept "One" from the home page.
        XCTAssertEqual(controller.tabs.count, 4)
        XCTAssertEqual(controller.activeIndex, 3, "⌘T left its tab active, after the click")
        XCTAssertEqual(controller.tabs[3].url, four.absoluteString)
        XCTAssertEqual(controller.currentTitle, "Four")
        XCTAssertEqual(controller.tabs[0].url, one.absoluteString, "the clicked tab kept its page")
        XCTAssertEqual(controller.tabs[0].title, "One")
    }

    /// A ⌘T taken with an address waiting opens on the home page first, so the
    /// new tab has somewhere to go back to — a tab that started at the address
    /// itself would have none.
    func testANewTabWithAWaitingAddressKeepsTheHomeEntryBehindIt() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let four = page("four.html", title: "Four")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        controller.newTab()
        controller.go(to: four.absoluteString)
        XCTAssertEqual(controller.tabs.count, 2, "both wait for the load")

        // A tab's title only moves once its load lands, so it says the address
        // has opened rather than that it has started loading.
        await Waiting.until { controller.tabs.count == 3 && controller.tabs[2].title == "Four" }
        XCTAssertEqual(controller.tabs[2].url, four.absoluteString)
        XCTAssertTrue(
            controller.tabs[2].page.canGoBack(),
            "the new tab loaded the home page before the address"
        )

        controller.backPressed()
        await Waiting.until { controller.tabs[2].title == "One" }
        XCTAssertEqual(
            controller.tabs[2].url,
            one.absoluteString,
            "going back in the new tab finds the home page it loaded first"
        )
        XCTAssertEqual(controller.currentAddress, one.absoluteString, "and the bar follows")
    }

    /// A history step loads another entry, so the tab's own copy of the URL and
    /// the address bar have to follow the entry now shown.
    func testGoingBackAndForwardFollowsTheEntryShown() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        // The tab's title only moves once its load lands, so it, unlike the
        // address, tells the two steps apart.
        controller.go(to: two.absoluteString)
        await Waiting.until { controller.tabs[0].title == "Two" }
        XCTAssertEqual(controller.currentAddress, two.absoluteString)

        controller.backPressed()
        await Waiting.until { controller.tabs[0].title == "One" }
        XCTAssertEqual(
            controller.tabs[0].url,
            one.absoluteString,
            "the tab follows the entry it shows, not the one it left"
        )
        XCTAssertEqual(controller.currentAddress, one.absoluteString, "and so does the address bar")

        controller.forwardPressed()
        await Waiting.until { controller.tabs[0].title == "Two" }
        XCTAssertEqual(controller.tabs[0].url, two.absoluteString)
        XCTAssertEqual(controller.currentAddress, two.absoluteString)
    }

    /// Put the keyboard in the address bar the way ⌘L does and type `text`
    /// there. Editing needs a window; it stays off the screen and the caller
    /// closes it.
    private func typeInAddressBar(
        _ text: String,
        of controller: BrowserViewController
    ) throws -> NSWindow {
        let window = showWindow(for: controller)
        controller.focusAddressBar()
        let editor = try XCTUnwrap(
            controller.addressBar.currentEditor() as? NSTextView,
            "the address bar holds the keyboard"
        )
        editor.string = text
        return window
    }

    /// What the user is typing in the address bar, as the field shows it.
    private func typed(_ controller: BrowserViewController) -> String? {
        (controller.addressBar.currentEditor() as? NSTextView)?.string
    }

    /// A load that ends mid-typing must leave the field the keyboard is in
    /// alone: the address bar is the user's while they edit it.
    func testALoadThatEndsWhileTypingLeavesTheAddressBarAlone() async throws {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.tabs[0].title == "One" }

        controller.go(to: two.absoluteString)
        let window = try typeInAddressBar("typing.example", of: controller)
        defer { window.orderOut(nil) }

        await Waiting.until { controller.tabs[0].title == "Two" }
        XCTAssertEqual(controller.tabs[0].url, two.absoluteString, "the load did finish")
        XCTAssertEqual(
            typed(controller),
            "typing.example",
            "the finished load left the text being typed in place"
        )
    }

    /// Leaving the bar without submitting drops the abandoned text: it shows
    /// the URL the page actually has.
    func testLeavingTheAddressBarWithoutSubmittingRestoresTheShownURL() async throws {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.tabs[0].title == "One" }

        controller.go(to: two.absoluteString)
        await Waiting.until { controller.tabs[0].title == "Two" }

        let window = try typeInAddressBar("typing.example", of: controller)
        defer { window.orderOut(nil) }
        window.makeFirstResponder(nil)

        XCTAssertNil(controller.addressBar.currentEditor(), "the bar no longer holds the keyboard")
        XCTAssertEqual(
            controller.currentAddress,
            two.absoluteString,
            "the abandoned text was dropped for the URL on screen"
        )
    }

    /// An address submitted during a load keeps the bar until its own load
    /// starts: leaving the field must not bring the old URL back in between.
    func testASubmittedAddressKeepsTheBarUntilItsLoadStarts() async throws {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        let window = try typeInAddressBar(three.absoluteString, of: controller)
        defer { window.orderOut(nil) }
        let editor = try XCTUnwrap(controller.addressBar.currentEditor() as? NSTextView)
        editor.insertNewline(nil)
        XCTAssertEqual(
            controller.currentAddress,
            three.absoluteString,
            "the submitted address is in the bar"
        )

        // Leaving the field while that address still waits for the load.
        window.makeFirstResponder(nil)
        XCTAssertEqual(
            controller.currentAddress,
            three.absoluteString,
            "the waiting address stays in the bar, not the page it is leaving"
        )

        await Waiting.until {
            controller.tabs[1].url == three.absoluteString && controller.tabs[1].title == "Three"
        }
        XCTAssertEqual(controller.currentAddress, three.absoluteString)
    }

    /// Switching tabs while an address waits must not put the shown tab's URL in
    /// the bar: the waiting address stays until its own load starts.
    func testChangingTabWithAnAddressWaitingKeepsTheWaitingAddress() async throws {
        let home = page("home.html", title: "Home")
        let two = page("two.html", title: "Two")
        let four = page("four.html", title: "Four")
        let controller = controller(home: home)
        await Waiting.until { controller.currentTitle == "Home" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.tabs[1].title == "Two" }

        // The window to read the bar in is the new tab's home load, so the home
        // page is swapped for one whose script keeps the engine busy: a plain
        // file finishes too fast to catch, and a huge document would weigh on
        // the whole suite. The document already loaded stays the cheap one.
        try """
        <html><head><title>Home</title></head><body><script>
        var s = 0; for (var i = 0; i < 4000000; i++) { s += i; }
        </script></body></html>
        """.write(to: home, atomically: true, encoding: .utf8)

        controller.reloadPressed()
        controller.selectTab(at: 0)
        controller.go(to: four.absoluteString)
        controller.newTab()
        controller.closeTab()

        // The reload ends, the switch is applied, and ⌘T opens a tab that is
        // still loading the home page.
        await Waiting.until { controller.tabs.count == 3 }
        XCTAssertTrue(
            controller.overlay.isShowing,
            "the new tab is still loading its home page: the bar is read in that window"
        )
        XCTAssertEqual(
            controller.currentAddress,
            four.absoluteString,
            "the waiting address, not the URL of the tab the switch revealed"
        )

        await Waiting.until { controller.tabs.count == 2 && controller.tabs[1].url == four.absoluteString }
        XCTAssertEqual(controller.currentAddress, four.absoluteString)
    }

    /// Return is not an abandonment: it opens what was typed.
    func testReturnInTheAddressBarOpensWhatWasTyped() async throws {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.tabs[0].title == "One" }

        let window = try typeInAddressBar(two.absoluteString, of: controller)
        defer { window.orderOut(nil) }
        let editor = try XCTUnwrap(controller.addressBar.currentEditor() as? NSTextView)
        editor.insertNewline(nil)

        await Waiting.until { controller.tabs[0].title == "Two" }
        XCTAssertEqual(controller.tabs[0].url, two.absoluteString, "Return submitted the typed URL")
    }

    /// An address queued during a load opens after it, but loading it must not
    /// replace what the user has typed in the bar meanwhile.
    func testAQueuedAddressDoesNotOverwriteTyping() async throws {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        controller.go(to: three.absoluteString)
        let window = try typeInAddressBar("typing.example", of: controller)
        defer { window.orderOut(nil) }

        await Waiting.until {
            controller.tabs.count == 2 && controller.tabs[1].title == "Three"
        }
        XCTAssertEqual(controller.tabs[1].url, three.absoluteString, "the queued address opened")
        XCTAssertEqual(typed(controller), "typing.example", "and the typed text stayed")
    }

    /// ⌘T loads the home page in a new tab; that must leave a field being typed
    /// in alone too.
    func testANewTabDoesNotOverwriteTyping() async throws {
        let one = page("one.html", title: "One")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        let window = try typeInAddressBar("typing.example", of: controller)
        defer { window.orderOut(nil) }

        controller.newTab()
        await Waiting.until { controller.tabs.count == 2 && controller.tabs[1].title == "One" }
        XCTAssertEqual(typed(controller), "typing.example", "the new tab's home load stayed out of the bar")
    }

    /// A wheel turned during a load moves the page that load brings, not the one
    /// it replaces: the step waits and lands when the load ends.
    func testAWheelDuringALoadScrollsWhenTheLoadEnds() async throws {
        let tall = tallPage("tall.html", title: "Tall")
        let two = tallPage("two.html", title: "Two")
        let controller = controller(home: tall)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.tabs[0].title == "Tall" }

        controller.addTab(loading: two.absoluteString)
        controller.scroll(by: -50, at: NSPoint(x: 20, y: 20))

        await Waiting.until { controller.tabs[1].title == "Two" }
        let page = try XCTUnwrap(controller.page)
        XCTAssertEqual(page.scrollY, 50, "the waiting wheel landed on the page the load brought")
    }

    /// A pointer move during a load drives `:hover` on the page that load brings.
    /// Asking the engine to hover that point again reports no change, which it
    /// only can if the queued position had already reached it.
    func testAHoverDuringALoadIsAppliedWhenTheLoadEnds() async throws {
        let hover = tallPage("hover.html", title: "Hover")
        let two = tallPage("two.html", title: "Two")
        let controller = controller(home: hover)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.tabs[0].title == "Hover" }

        controller.addTab(loading: two.absoluteString)
        controller.handleMouseMove(NSPoint(x: 20, y: 20))

        await Waiting.until { controller.tabs[1].title == "Two" }
        let page = try XCTUnwrap(controller.page)
        XCTAssertFalse(
            page.pointer(x: 20, y: 20).changed,
            "the queued pointer reached the engine, so hovering that point changes nothing"
        )
    }

    /// The status line names what a load is holding back, in the order it will
    /// run and at the head of the line — the label truncates at its end — and
    /// stops naming it once the load has drained.
    func testTheStatusLineNamesWhatWaitsDuringALoad() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let four = page("four.html", title: "Four")
        let controller = controller(home: one)
        await Waiting.until { controller.tabs[0].title == "One" }

        controller.addTab(loading: two.absoluteString)
        XCTAssertFalse(controller.currentStatus.contains("Waiting"), "nothing waits yet")

        controller.newTab()
        controller.go(to: four.absoluteString)
        controller.scroll(by: -50, at: NSPoint(x: 20, y: 20))
        controller.handleMouseMove(NSPoint(x: 20, y: 20))
        XCTAssertTrue(
            controller.currentStatus.hasPrefix("Waiting: ⌘T, address, scroll"),
            "the line names them first, in the order they will run: \(controller.currentStatus)"
        )

        await Waiting.until { controller.tabs.count == 3 && controller.currentTitle == "Four" }
        XCTAssertFalse(
            controller.currentStatus.contains("Waiting"),
            "the drained file leaves no trace: \(controller.currentStatus)"
        )
    }

    func testAReloadAskedForDuringALoadRunsWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        // Tab 0's file goes away while only tab 1 is loading, so the queued
        // reload has something to fail on and the test cannot race the load.
        try? FileManager.default.removeItem(at: one)
        controller.selectTab(at: 0)
        controller.reloadPressed()

        await Waiting.until { controller.activeIndex == 0 && controller.tabs[0].failure != nil }
        XCTAssertEqual(controller.tabs.count, 2, "the reload did not touch the tab set")
        XCTAssertNil(controller.tabs[1].failure, "it ran on the tab that was showing")
        XCTAssertTrue(
            controller.currentStatus.hasPrefix("Load failed"),
            "the reload ran and reported its failure, got \(controller.currentStatus)"
        )
    }

    func testBackAskedForDuringALoadRunsWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.go(to: two.absoluteString)
        await Waiting.until { controller.currentTitle == "Two" }

        controller.go(to: three.absoluteString)
        controller.backPressed()

        await Waiting.until { controller.currentTitle == "Two" }
        XCTAssertEqual(
            controller.currentTitle,
            "Two",
            "the back ran once the load ended instead of being lost"
        )
    }

    func testForwardAskedForDuringALoadRunsWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.go(to: two.absoluteString)
        await Waiting.until { controller.currentTitle == "Two" }
        controller.backPressed()
        await Waiting.until { controller.currentTitle == "One" }

        // Reloading keeps the forward entry, and gives the load to wait on.
        controller.reloadPressed()
        controller.forwardPressed()

        await Waiting.until { controller.currentTitle == "Two" }
        XCTAssertEqual(
            controller.currentTitle,
            "Two",
            "the forward ran once the load ended instead of being lost"
        )
    }

    func testOnlyTheLastClickDuringALoadIsKept() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        controller.addTab(loading: three.absoluteString)
        controller.selectTab(at: 1)
        controller.selectTab(at: 0)
        XCTAssertEqual(controller.activeIndex, 2, "the clicks wait for the load")

        await Waiting.until {
            !controller.overlay.isShowing && controller.activeIndex == 0
        }
        XCTAssertEqual(controller.currentTitle, "One", "the last click is the one kept")
        XCTAssertTrue(controller.page === controller.tabs[0].page)
    }

    func testClosingDuringALoadClosesWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        controller.closeTab()
        XCTAssertEqual(controller.tabs.count, 2, "the close waits for the load")

        await Waiting.until { controller.tabs.count == 1 }
        XCTAssertEqual(controller.tabs.count, 1)
        XCTAssertEqual(controller.activeIndex, 0)
        XCTAssertEqual(controller.currentTitle, "One", "the surviving tab is shown again")
    }

    func testTheStripScrollsToTheActiveTab() async throws {
        let title = "A tab title long enough to take up space"
        let one = page("one.html", title: title)
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == title }

        controller.view.frame = NSRect(x: 0, y: 0, width: 420, height: 800)
        controller.view.layoutSubtreeIfNeeded()

        let scroll = try XCTUnwrap(scrollView(in: controller.view))
        let strip = try XCTUnwrap(scroll.documentView as? NSStackView)

        for expected in 2...5 {
            controller.newTab()
            await Waiting.until {
                controller.tabs.count == expected && !controller.overlay.isShowing
            }
        }
        controller.view.layoutSubtreeIfNeeded()

        let active = strip.arrangedSubviews[controller.activeIndex]
        XCTAssertGreaterThan(
            scroll.contentView.bounds.origin.x,
            0,
            "the strip scrolled right to reach the new tab"
        )
        XCTAssertTrue(
            scroll.contentView.bounds.contains(active.frame),
            "the active tab is fully in view: \(active.frame) within \(scroll.contentView.bounds)"
        )
    }

    func testTheStripShowsOneButtonPerTab() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        let labels = tabButtons(in: controller.view).map(\.title)
        XCTAssertEqual(labels, controller.tabs.map(\.stripLabel))
    }

    // MARK: - Closing, selecting, reopening

    private func closeButtons(in view: NSView) -> [NSButton] {
        var found: [NSButton] = []
        if let button = view as? NSButton,
           let id = button.identifier?.rawValue, id.hasPrefix("close-tab-") {
            found.append(button)
        }
        for sub in view.subviews {
            found += closeButtons(in: sub)
        }
        return found
    }

    private func menuItem(tag: Int) -> NSMenuItem {
        let item = NSMenuItem()
        item.tag = tag
        return item
    }

    /// Every tab has its own ×, and pressing the × of a background tab closes
    /// that tab, not the one on screen.
    func testEachTabHasItsOwnCloseButton() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        let closes = closeButtons(in: controller.view)
        XCTAssertEqual(closes.count, 2, "one × per tab")
        XCTAssertEqual(closes.map(\.tag), [0, 1])
        XCTAssertEqual(closes[0].accessibilityLabel(), "Close Tab")
        XCTAssertEqual(
            closes.compactMap { $0.identifier?.rawValue },
            ["close-tab-0", "close-tab-1"]
        )

        closes[0].performClick(nil)

        XCTAssertEqual(controller.tabs.count, 1)
        XCTAssertEqual(controller.tabs[0].title, "Two", "the × closed the tab it sits on")
        XCTAssertEqual(controller.activeIndex, 0)
        XCTAssertEqual(controller.currentTitle, "Two", "the tab on screen stayed on screen")
    }

    /// The × of a tab pressed during a load waits, then closes the tab the user
    /// pointed at — not whichever tab is active by then.
    func testACloseButtonDuringALoadClosesThatTabWhenTheLoadEnds() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        XCTAssertEqual(controller.tabs.count, 2)
        closeButtons(in: controller.view)[0].performClick(nil)
        XCTAssertEqual(controller.tabs.count, 2, "the close waits for the load")

        await Waiting.until { controller.tabs.count == 1 }
        XCTAssertEqual(controller.tabs[0].url, two.absoluteString, "the tab that was clicked closed")
        XCTAssertEqual(controller.activeIndex, 0)
        XCTAssertEqual(controller.currentTitle, "Two")
    }

    /// A middle click on a tab closes it: the recognizer the strip installs
    /// names the tab it landed on.
    func testAMiddleClickClosesTheTabItLandsOn() async throws {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        let row = try XCTUnwrap(tabButtons(in: controller.view)[0].superview)
        let middle = try XCTUnwrap(
            row.gestureRecognizers
                .compactMap { $0 as? NSClickGestureRecognizer }
                .first { $0.buttonMask == 1 << 2 },
            "the tab carries a middle-click target"
        )
        controller.middleClickTab(middle)

        XCTAssertEqual(controller.tabs.count, 1)
        XCTAssertEqual(controller.tabs[0].title, "Two", "the middle click closed the tab under it")
        XCTAssertEqual(controller.activeIndex, 0)
    }

    /// ⌘1…⌘8 name a tab by position; ⌘9 is the last one whatever the count.
    func testCommandOneThroughNineShowsThatTab() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }
        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }
        controller.addTab(loading: three.absoluteString)
        await Waiting.until { controller.tabs.count == 3 && controller.currentTitle == "Three" }

        controller.selectTabNumber(menuItem(tag: 1))
        XCTAssertEqual(controller.activeIndex, 0)
        XCTAssertEqual(controller.currentTitle, "One")

        controller.selectTabNumber(menuItem(tag: 9))
        XCTAssertEqual(controller.activeIndex, 2, "⌘9 is the last tab")

        controller.selectTabNumber(menuItem(tag: 7))
        XCTAssertEqual(controller.activeIndex, 2, "a number with no tab behind it changes nothing")
    }

    /// ⌃Tab and ⌃⇧Tab move one tab and wrap at either end.
    func testControlTabCyclesThroughTheTabsAndWraps() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }
        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }
        controller.addTab(loading: three.absoluteString)
        await Waiting.until { controller.tabs.count == 3 && controller.currentTitle == "Three" }

        controller.selectNextTab()
        XCTAssertEqual(controller.activeIndex, 0, "next after the last wraps to the first")
        controller.selectPreviousTab()
        XCTAssertEqual(controller.activeIndex, 2, "previous from the first wraps to the last")
        controller.selectPreviousTab()
        XCTAssertEqual(controller.activeIndex, 1)
    }

    /// Two ⌃Tabs during one load count from the tab the first one asked for,
    /// not from the tab that is still loading, so they move two tabs.
    func testTwoControlTabsDuringALoadMoveTwoTabs() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        controller.selectNextTab()
        controller.selectNextTab()

        await Waiting.until { !controller.overlay.isShowing }
        XCTAssertEqual(controller.activeIndex, 1)
        XCTAssertEqual(controller.currentTitle, "Two")
    }

    /// ⇧⌘T brings the last closed tab back where it was; once the stack is
    /// empty another press does nothing.
    func testReopeningRestoresTheLastClosedTabAtItsPlace() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let three = page("three.html", title: "Three")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }
        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }
        controller.addTab(loading: three.absoluteString)
        await Waiting.until { controller.tabs.count == 3 && controller.currentTitle == "Three" }

        controller.selectTab(at: 1)
        controller.closeTab()
        XCTAssertEqual(controller.tabs.count, 2)
        XCTAssertEqual(controller.currentTitle, "Three")

        controller.reopenClosedTab()
        await Waiting.until { controller.tabs.count == 3 && controller.tabs[1].title == "Two" }
        XCTAssertEqual(controller.tabs[1].url, two.absoluteString)
        XCTAssertEqual(controller.activeIndex, 1, "it comes back at the place it had")
        XCTAssertEqual(controller.currentTitle, "Two")

        controller.reopenClosedTab()
        XCTAssertEqual(controller.tabs.count, 3, "there was nothing left to reopen")
    }

    // MARK: - Links

    /// A page whose whole viewport is one link, so a hover or click anywhere
    /// lands on it whatever the window measures.
    private func linkPage(
        _ name: String,
        title: String,
        href: String,
        target: String? = nil
    ) -> URL {
        let url = directory.appendingPathComponent(name)
        let targetAttribute = target.map { " target=\"\($0)\"" } ?? ""
        let html = "<html><head><title>\(title)</title></head>"
            + "<body style=\"margin:0\">"
            + "<a href=\"\(href)\"\(targetAttribute) "
            + "style=\"display:block;height:2000px\">link</a>"
            + "</body></html>"
        try! html.write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    private func surface(in view: NSView) -> PageSurfaceView? {
        if let surface = view as? PageSurfaceView { return surface }
        for sub in view.subviews {
            if let found = surface(in: sub) { return found }
        }
        return nil
    }

    /// Hovering a link names its URL in the status line, and leaving the page
    /// brings the page state back.
    func testHoveringALinkShowsItsURLInTheStatusLine() async {
        let two = page("two.html", title: "Two")
        let links = linkPage("links.html", title: "Links", href: two.absoluteString)
        let controller = controller(home: links)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.currentTitle == "Links" }

        XCTAssertFalse(controller.currentStatus.contains(two.absoluteString))
        // The hover runs on the engine thread, so its answer lands on the main
        // queue (ADR 0059); the line is checked once it has.
        controller.handleMouseMove(NSPoint(x: 20, y: 20))
        await Waiting.until { controller.currentStatus == two.absoluteString }

        controller.pointerExited()
        XCTAssertFalse(
            controller.currentStatus.contains(two.absoluteString),
            "leaving the page dropped the preview: \(controller.currentStatus)"
        )
    }

    /// ⌘-click opens the link beside the page: the page that was showing keeps
    /// its content and a new active tab loads the link.
    func testCommandClickOpensALinkInANewTab() async {
        let two = page("two.html", title: "Two")
        let links = linkPage("links.html", title: "Links", href: two.absoluteString)
        let controller = controller(home: links)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.currentTitle == "Links" }

        controller.clickPage(at: NSPoint(x: 20, y: 20), newTab: true)

        await Waiting.until { controller.tabs.count == 2 && controller.tabs.last?.title == "Two" }
        guard controller.tabs.count == 2 else {
            return XCTFail("the link did not open a second tab: \(controller.tabs.count)")
        }
        XCTAssertEqual(controller.tabs[0].title, "Links", "the page that was showing stayed")
        XCTAssertEqual(controller.tabs[1].url, two.absoluteString)
        XCTAssertEqual(controller.activeIndex, 1, "the new tab is the one shown")
    }

    /// A plain click on a link that names a new-tab target opens it beside the
    /// page: the page that was showing keeps its content and a new active tab
    /// loads the link.
    private func assertTargetOpensInANewTab(_ target: String) async {
        let two = page("two.html", title: "Two")
        let links = linkPage(
            "target.html",
            title: "Target",
            href: two.absoluteString,
            target: target
        )
        let controller = controller(home: links)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.currentTitle == "Target" }

        controller.clickPage(at: NSPoint(x: 20, y: 20), newTab: false)

        await Waiting.until { controller.tabs.count == 2 && controller.tabs.last?.title == "Two" }
        guard controller.tabs.count == 2 else {
            return XCTFail("target=\(target) did not open a second tab: \(controller.tabs.count)")
        }
        XCTAssertEqual(controller.tabs[0].title, "Target", "the page was not replaced")
        XCTAssertEqual(controller.tabs[1].url, two.absoluteString)
        XCTAssertEqual(controller.activeIndex, 1)
    }

    /// A plain click on a link that names `target="_blank"` opens it in a new
    /// tab.
    func testALinkWithTargetBlankOpensInANewTab() async {
        await assertTargetOpensInANewTab("_blank")
    }

    /// A link that names a target opens a new tab too: the shell keeps no
    /// named browsing contexts to reuse.
    func testALinkWithANamedTargetOpensInANewTab() async {
        await assertTargetOpensInANewTab("results")
    }

    /// `target="_self"` is not a new-tab target: the link replaces the page in
    /// the tab that was showing.
    func testALinkWithTargetSelfStaysInTheCurrentTab() async {
        let two = page("two.html", title: "Two")
        let links = linkPage(
            "self.html",
            title: "Self",
            href: two.absoluteString,
            target: "_self"
        )
        let controller = controller(home: links)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.currentTitle == "Self" }

        controller.clickPage(at: NSPoint(x: 20, y: 20), newTab: false)

        await Waiting.until { controller.currentTitle == "Two" }
        XCTAssertEqual(controller.tabs.count, 1, "target=_self opened a second tab")
        XCTAssertEqual(controller.tabs[0].url, two.absoluteString)
        XCTAssertEqual(controller.activeIndex, 0)
    }

    /// The shell's target classification mirrors the engine's
    /// `opens_in_new_tab`: only `_self`, `_parent` and `_top` keep the page,
    /// whatever their case; `_blank` and every name open a tab.
    func testOnlyTargetsThatOpenATabDo() {
        func opens(_ target: String?) -> Bool {
            Page.ClickNavigation(
                url: "https://example.test/",
                referrerPolicy: nil,
                target: target
            ).opensInNewTab
        }

        XCTAssertFalse(opens(nil))
        XCTAssertFalse(opens(""))
        XCTAssertFalse(opens("_self"))
        XCTAssertFalse(opens("_SELF"))
        XCTAssertFalse(opens("_parent"))
        XCTAssertFalse(opens("_PARENT"))
        XCTAssertFalse(opens("_top"))
        XCTAssertFalse(opens("_Top"))
        XCTAssertTrue(opens("_blank"))
        XCTAssertTrue(opens("_BLANK"))
        XCTAssertTrue(opens("results"))
    }

    /// A middle click on the page is wired to the new-tab path, and one that
    /// lands on no link changes nothing.
    func testMiddleClickOnAPageWithoutALinkDoesNothing() async throws {
        let plain = page("plain.html", title: "Plain", paragraphs: 2)
        let controller = controller(home: plain)
        let window = showWindow(for: controller)
        defer { window.orderOut(nil) }
        await Waiting.until { controller.currentTitle == "Plain" }

        let surface = try XCTUnwrap(surface(in: controller.view))
        XCTAssertTrue(
            surface.gestureRecognizers.contains {
                ($0 as? NSClickGestureRecognizer)?.buttonMask == 1 << 2
            },
            "the page carries a middle-click target"
        )

        controller.clickPage(at: NSPoint(x: 400, y: 300), newTab: true)
        XCTAssertEqual(controller.tabs.count, 1, "a middle click on empty page opens nothing")
    }
}
