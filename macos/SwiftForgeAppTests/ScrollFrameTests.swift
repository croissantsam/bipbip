// ScrollFrameTests.swift — the shell's scroll path, checked at the view's pixels.
//
// A scroll reuses the engine's previous frame and repaints only the strip it
// revealed, and the shell hands that frame over through a reused buffer. This
// hosts the app, drives the same `PageSurfaceView` the window uses, and compares
// every damaged frame with a full repaint of the same offset, byte for byte,
// background and CoreText alike.

import AppKit
import XCTest

@testable import SwiftForge

// The hooks it drives (`onFrameDrawn`, `captureBitmap`) only exist in Debug.
#if DEBUG
@MainActor
final class ScrollFrameTests: XCTestCase {
    private var window: NSWindow!

    override func setUp() {
        super.setUp()
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 240),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        // A real window (the view needs one to rasterize) but off the screen.
        window.setFrameOrigin(NSPoint(x: -20_000, y: -20_000))
    }

    override func tearDown() {
        window.orderOut(nil)
        window = nil
        super.tearDown()
    }

    /// A long page whose sections have distinct colours and a few lines of text,
    /// so a strip painted at the wrong offset — or not painted at all — shows.
    private func longPage() throws -> String {
        var html = "<html><head><style>body{margin:0;font-family:Helvetica;color:#ffffff}"
        html += "h2{margin:0 0 10px 0;font-size:20px}"
        html += "p{margin:0 0 8px 0;font-size:15px;line-height:19px}</style></head><body>"
        for section in 0..<30 {
            let color = String(
                format: "#%02x%02x%02x",
                (section * 37) % 200, (section * 53) % 200, (section * 11) % 200
            )
            html += "<section style=\"height:400px;padding:20px 40px;box-sizing:border-box;"
            html += "background:\(color)\">"
            html += "<h2>Section \(section)</h2>"
            for line in 0..<5 {
                html += "<p>Section \(section) line \(line): the quick brown fox jumps over the lazy dog.</p>"
            }
            html += "</section>"
        }
        html += "</body></html>"
        let url = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-scroll-\(UUID().uuidString).html")
        try html.write(to: url, atomically: true, encoding: .utf8)
        return url.path
    }

    func testDamagedScrollFramesMatchAFullRepaint() throws {
        TestEngine.inProcess()
        let path = try longPage()
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let page = try XCTUnwrap(engine.makePage())
        let view = PageSurfaceView(frame: NSRect(x: 0, y: 0, width: 400, height: 240))
        window.contentView = view
        window.orderBack(nil)

        XCTAssertTrue(page.loadFile(path).ok, "the local page loads")
        page.setViewport(width: 400, height: 240, scale: 2)
        XCTAssertGreaterThan(page.contentHeight, 400, "the page is longer than the viewport")
        XCTAssertEqual(page.pixelWidth, 800, "a 2x frame is twice the viewport wide")
        XCTAssertEqual(page.pixelHeight, 480, "and twice as tall")

        var runsDrawn = 0
        var textSeconds: Double = -1
        view.onFrameDrawn = { _, text, runs in
            runsDrawn = max(runsDrawn, runs)
            textSeconds = max(textSeconds, text)
        }

        func present() {
            let filled = view.present(
                width: page.pixelWidth,
                height: page.pixelHeight,
                textRunsJSON: page.textRunsJSON()
            ) { dst, count in
                page.copyPixels(into: dst, capacity: count)
            }
            XCTAssertTrue(filled, "the frame reaches the view")
        }

        func capture() throws -> NSBitmapImageRep {
            view.needsDisplay = true
            view.displayIfNeeded()
            return try XCTUnwrap(view.captureBitmap())
        }

        // Wheel steps, a sub-pixel one (a whole device pixel at 2x, which the
        // engine quantizes to), and a jump past the viewport that it repaints
        // from scratch.
        for y in [Float(17), 34, 51, 68, 100.5, 400] {
            page.setScroll(y)
            present()
            let damaged = try capture()

            // The same offset painted from nothing: the reference no torn or
            // ghosted frame can match.
            page.render()
            present()
            let reference = try capture()

            let differing = Self.differingRows(damaged, reference)
            XCTAssertTrue(
                differing.isEmpty,
                "frame at y=\(y): \(differing.count) rows differ from a full repaint, first \(differing.prefix(5))"
            )
        }

        XCTAssertGreaterThan(runsDrawn, 0, "the CoreText pass drew the page's runs")
        XCTAssertGreaterThan(textSeconds, 0, "and reported what it cost")
    }

    /// A page with two boxes far apart, so one change damages one small rect.
    private func twoBoxPage() throws -> String {
        let html = """
        <html><head><style>body{margin:0;background:#ffffff;font-family:Helvetica}
        #a{position:absolute;left:20px;top:20px;width:40px;height:40px;background:#ff0000}
        #b{position:absolute;left:260px;top:160px;width:40px;height:40px;background:#00ff00}
        </style></head><body><div id="a"></div><div id="b"></div></body></html>
        """
        let url = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-damage-\(UUID().uuidString).html")
        try html.write(to: url, atomically: true, encoding: .utf8)
        return url.path
    }

    /// Patching the damaged rects into the frame already on screen must give
    /// the same pixels as blitting that whole frame into a clean buffer.
    func testAPatchedFrameMatchesAFullBlitAtTheSameOffset() throws {
        TestEngine.inProcess()
        let path = try twoBoxPage()
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let page = try XCTUnwrap(engine.makePage())
        let view = PageSurfaceView(frame: NSRect(x: 0, y: 0, width: 400, height: 240))
        window.contentView = view
        window.orderBack(nil)

        XCTAssertTrue(page.loadFile(path).ok, "the local page loads")
        page.setViewport(width: 400, height: 240, scale: 2)

        func presentFull() {
            let filled = view.present(
                width: page.pixelWidth,
                height: page.pixelHeight,
                textRunsJSON: page.textRunsJSON()
            ) { dst, count in
                page.copyPixels(into: dst, capacity: count)
            }
            XCTAssertTrue(filled, "the frame reaches the view")
        }

        func capture() throws -> NSBitmapImageRep {
            view.needsDisplay = true
            view.displayIfNeeded()
            return try XCTUnwrap(view.captureBitmap())
        }

        presentFull()
        // One box turns blue: the engine reports that box, and the view patches
        // it into the frame it already shows.
        _ = page.evalString("document.getElementById('a').style.background = '#0000ff'")
        // `evalString` only runs the script; `render` paints the frame it changed.
        page.render()
        let damage = page.damage()
        XCTAssertEqual(damage.rects.count, 1, "one box changed")
        XCTAssertEqual(damage.shift, 0, "nothing scrolled")
        XCTAssertTrue(view.canPatch(width: page.pixelWidth, height: page.pixelHeight))
        let patched = view.presentDamage(
            width: page.pixelWidth,
            height: page.pixelHeight,
            textRunsJSON: page.textRunsJSON()
        ) { dst, stride in
            page.copyDamage(into: dst, stride: stride)
        }
        XCTAssertTrue(patched, "the damaged rect reached the view")
        let damagedFrame = try capture()

        // The reference: the same frame copied whole into a clean buffer.
        presentFull()
        let reference = try capture()

        let differing = Self.differingRows(damagedFrame, reference)
        XCTAssertTrue(
            differing.isEmpty,
            "\(differing.count) rows differ from a full blit, first \(differing.prefix(5))"
        )
    }

    /// A damaged frame invalidates the rects it painted, not the whole view:
    /// the point of the patch path is that the rest of the frame is untouched.
    func testTheDirtyRectIsTheDamagedRect() throws {
        TestEngine.inProcess()
        let path = try twoBoxPage()
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let page = try XCTUnwrap(engine.makePage())
        let view = PageSurfaceView(frame: NSRect(x: 0, y: 0, width: 400, height: 240))
        window.contentView = view
        window.orderBack(nil)

        XCTAssertTrue(page.loadFile(path).ok, "the local page loads")
        page.setViewport(width: 400, height: 240, scale: 2)
        XCTAssertTrue(
            view.present(width: page.pixelWidth, height: page.pixelHeight,
                         textRunsJSON: page.textRunsJSON()) { dst, count in
                page.copyPixels(into: dst, capacity: count)
            }
        )

        _ = page.evalString("document.getElementById('b').style.background = '#0000ff'")
        // `evalString` only runs the script; `render` paints the frame it changed.
        page.render()
        let damage = page.damage()
        XCTAssertFalse(damage.rects.isEmpty)
        XCTAssertTrue(
            view.presentDamage(width: page.pixelWidth, height: page.pixelHeight,
                               textRunsJSON: page.textRunsJSON()) { dst, stride in
                page.copyDamage(into: dst, stride: stride)
            }
        )

        let scale = view.bounds.width / CGFloat(page.pixelWidth)
        let expected = damage.rects.map {
            $0.inView(scale: scale, viewHeight: view.bounds.height)
        }
        XCTAssertEqual(view.lastDirtyRects.count, expected.count)
        for (got, want) in zip(view.lastDirtyRects, expected) {
            XCTAssertEqual(got, want, "the view invalidated the engine's rect")
        }
        XCTAssertFalse(
            view.lastDirtyRects.contains(view.bounds),
            "a damaged frame must not invalidate the whole view"
        )
    }

    /// Every device row whose bytes differ — background and text alike.
    private static func differingRows(_ a: NSBitmapImageRep, _ b: NSBitmapImageRep) -> [Int] {
        guard a.pixelsWide == b.pixelsWide, a.pixelsHigh == b.pixelsHigh,
              let pa = a.bitmapData, let pb = b.bitmapData
        else { return [-1] }
        let rowBytes = min(a.bytesPerRow, b.bytesPerRow)
        var rows: [Int] = []
        for y in 0..<a.pixelsHigh
        where memcmp(pa + y * a.bytesPerRow, pb + y * b.bytesPerRow, rowBytes) != 0 {
            rows.append(y)
        }
        return rows
    }
}
#endif
