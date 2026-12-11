// CaretWindowTests.swift — where the input method's candidate window opens.
//
// The engine reports the caret's box in viewport CSS pixels with each frame,
// the shell keeps it on the surface, and `NSTextInputClient.firstRect` turns it
// into screen coordinates. A fallback (no caret) opens the window in the middle
// of the page, so the assertions below tell an answer from the fallback.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class CaretWindowTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        TestEngine.inProcess()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-caret-window-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    private func editablePage() -> URL {
        let url = directory.appendingPathComponent("edit.html")
        let html = "<html><head><title>Edit</title></head><body style=\"margin:0\">"
            + "<div id=\"e\" contenteditable "
            + "style=\"font-family:monospace;font-size:20px;line-height:24px\">abcdef</div>"
            + "</body></html>"
        try? html.write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    private func surface(in view: NSView) -> PageSurfaceView? {
        if let surface = view as? PageSurfaceView { return surface }
        for sub in view.subviews {
            if let found = surface(in: sub) { return found }
        }
        return nil
    }

    /// A click places the caret, the frame names the caret's box, and
    /// `firstRect` answers that box in screen space — not the middle of the page.
    func testTheCandidateWindowOpensAtTheCaret() async throws {
        let url = editablePage()
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let controller = BrowserViewController(
            engine: engine,
            home: url.absoluteString,
            history: temporaryHistoryStore()
        )
        controller.loadViewIfNeeded()

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 600),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.setFrameOrigin(NSPoint(x: -20_000, y: -20_000))
        window.contentViewController = controller
        defer { window.orderOut(nil) }
        await Waiting.until { controller.currentTitle == "Edit" }
        controller.view.layoutSubtreeIfNeeded()

        let surface = try XCTUnwrap(surface(in: controller.view))
        let top = surface.bounds.height
        // Menlo at 20 px advances about 12.04 px a glyph: a click 27 px in
        // places the caret between `b` and `c`, on the first line.
        let clicked = NSPoint(x: 27, y: top - 8)
        controller.clickPage(at: clicked, newTab: false)

        await Waiting.until { surface.imeCaretRect != nil }
        let caret = try XCTUnwrap(surface.imeCaretRect, "the frame named the caret")
        XCTAssertEqual(caret.minX, 27, accuracy: 4, "the caret box starts after two glyphs")
        XCTAssertEqual(caret.minY, 0, accuracy: 10, "the caret is on the first line")

        let rect = surface.firstRect(
            forCharacterRange: NSRange(location: 0, length: 0),
            actualRange: nil
        )
        let expected = window.convertPoint(toScreen: surface.convert(clicked, to: nil))
        XCTAssertEqual(
            rect.minX, expected.x, accuracy: 10,
            "the candidate window opens at the caret's column"
        )
        XCTAssertEqual(
            rect.midY, expected.y, accuracy: 14,
            "the candidate window opens on the caret's line"
        )
    }
}
