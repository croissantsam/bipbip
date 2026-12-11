// TabMiddleClickTests.swift — the middle click on a tab row.
//
// SwiftUI has no gesture for mouse button 2, so each row carries a thin AppKit
// view (`TabMiddleClickView`) that claims only that button. These tests pin the
// rule it uses to claim an event, and that a claimed click closes the tab the
// row belongs to — not whichever tab is on screen.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class TabMiddleClickTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        TestEngine.inProcess()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-middle-\\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    private func page(_ name: String, title: String) -> URL {
        let url = directory.appendingPathComponent(name)
        try! "<html><head><title>\(title)</title></head><body><p>\(title)</p></body></html>"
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

    /// A click with the middle button, as AppKit delivers it to the row.
    private func middleClickUp() -> NSEvent {
        NSEvent.mouseEvent(
            with: .otherMouseUp,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            eventNumber: 0,
            clickCount: 1,
            pressure: 0
        )!
    }

    /// Only the middle button is the row's: a left click belongs to the tab's
    /// own button, and a right click to the menu system.
    func testOnlyTheMiddleButtonIsClaimed() {
        XCTAssertTrue(TabMiddleClickView.claims(buttonNumber: 2, type: .otherMouseUp))
        XCTAssertTrue(TabMiddleClickView.claims(buttonNumber: 2, type: .otherMouseDown))
        XCTAssertFalse(
            TabMiddleClickView.claims(buttonNumber: 0, type: .leftMouseUp),
            "a left click selects the tab instead"
        )
        XCTAssertFalse(
            TabMiddleClickView.claims(buttonNumber: 1, type: .rightMouseDown),
            "a right click belongs to the menu system"
        )
        XCTAssertFalse(
            TabMiddleClickView.claims(buttonNumber: 2, type: .mouseMoved),
            "a move is not a click"
        )
    }

    /// A middle click on a tab closes the tab it lands on, and the tab on screen
    /// stays on screen.
    func testAMiddleClickClosesTheTabItLandsOn() async {
        let one = page("one.html", title: "One")
        let two = page("two.html", title: "Two")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        controller.addTab(loading: two.absoluteString)
        await Waiting.until { controller.tabs.count == 2 && controller.currentTitle == "Two" }

        let background = controller.tabs[0]
        let row = TabMiddleClickView()
        row.model = controller.chrome
        row.tabID = background.id

        row.otherMouseUp(with: middleClickUp())

        XCTAssertEqual(controller.tabs.count, 1, "the tab the click landed on closed")
        XCTAssertEqual(controller.tabs[0].title, "Two", "the tab on screen stayed")
        XCTAssertEqual(controller.activeIndex, 0)
        XCTAssertEqual(controller.currentTitle, "Two")
    }

    /// A row can outlive its tab (a closing during a load); a click with no tab
    /// to name changes nothing.
    func testAClickWithNoTabChangesNothing() async {
        let one = page("one.html", title: "One")
        let controller = controller(home: one)
        await Waiting.until { controller.currentTitle == "One" }

        let row = TabMiddleClickView()
        row.model = controller.chrome
        row.otherMouseUp(with: middleClickUp())

        XCTAssertEqual(controller.tabs.count, 1, "nothing was named, so nothing closed")
    }
}
