// WindowTitleTests.swift — the window follows the document's title.
//
// The caption rule on its own, then the controller reading a loaded document's
// title through the engine.

import XCTest

@testable import SwiftForge

@MainActor
final class WindowTitleTests: XCTestCase {
    func testTheDocumentTitleWins() {
        XCTAssertEqual(
            WindowTitle.forDocument(title: "Hello, page", url: "https://example.com/x"),
            "Hello, page"
        )
    }

    func testTheTitleIsTrimmed() {
        XCTAssertEqual(
            WindowTitle.forDocument(title: "  Hello\n ", url: "https://example.com/x"),
            "Hello"
        )
    }

    func testAnEmptyTitleFallsBackToTheHost() {
        XCTAssertEqual(
            WindowTitle.forDocument(title: "   ", url: "https://example.com/deep/path"),
            "example.com"
        )
    }

    func testAFileFallsBackToItsName() {
        XCTAssertEqual(
            WindowTitle.forDocument(title: "", url: "file:///tmp/report.html"),
            "report.html"
        )
    }

    func testNothingUsableFallsBackToTheAppName() {
        XCTAssertEqual(WindowTitle.forDocument(title: "", url: ""), WindowTitle.fallback)
        XCTAssertEqual(
            WindowTitle.forDocument(title: "", url: "about:blank"),
            WindowTitle.fallback
        )
    }

    func testATabLabelIsTheCaptionShortenedToFit() {
        XCTAssertEqual(
            WindowTitle.tabLabel(title: "Short", url: "https://example.com"),
            "Short"
        )
        let long = String(repeating: "a", count: 60)
        let label = WindowTitle.tabLabel(title: long, url: "https://example.com")
        XCTAssertEqual(label.count, 24)
        XCTAssertTrue(label.hasSuffix("…"), label)
        XCTAssertEqual(
            WindowTitle.tabLabel(title: "", url: "https://example.com/page"),
            "example.com",
            "an untitled tab is still identifiable"
        )
    }

    func testTheControllerShowsTheLoadedDocumentsTitle() async throws {
        TestEngine.inProcess()
        let directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-title-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let file = directory.appendingPathComponent("page.html")
        try "<html><head><title>A Loaded Title</title></head><body><p>hi</p></body></html>"
            .write(to: file, atomically: true, encoding: .utf8)

        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let controller = BrowserViewController(
            engine: engine,
            home: file.absoluteString,
            history: temporaryHistoryStore()
        )
        controller.loadViewIfNeeded()

        await Waiting.until { controller.currentTitle == "A Loaded Title" }
        XCTAssertEqual(controller.currentTitle, "A Loaded Title")
        XCTAssertEqual(controller.page?.title, "A Loaded Title")
    }
}
