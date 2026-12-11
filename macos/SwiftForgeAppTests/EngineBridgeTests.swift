// EngineBridgeTests.swift — the damage wrappers, checked at the ABI (ADR 0055).
//
// The shell patches a region only when the engine says which region changed and
// in which pixel grid. If the wrapper mixed points and device pixels, or read
// the rects after another render, the shell would patch the wrong bytes and a
// stale rectangle would stay on screen with nothing to catch it.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class EngineBridgeTests: XCTestCase {
    /// Two boxes far apart, so a change to one has a rect of its own.
    private func twoBoxPage() throws -> String {
        let html = """
        <html><head><style>body{margin:0;background:#ffffff}
        #a{position:absolute;left:20px;top:20px;width:40px;height:40px;background:#ff0000}
        #b{position:absolute;left:260px;top:160px;width:40px;height:40px;background:#00ff00}
        </style></head><body><div id="a"></div><div id="b"></div></body></html>
        """
        let url = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-bridge-damage-\(UUID().uuidString).html")
        try html.write(to: url, atomically: true, encoding: .utf8)
        return url.path
    }

    /// The wrapper answers the damage in device pixels, with the shift the
    /// engine reported, and reads both in one engine job.
    func testTheWrapperReadsTheDamageRectsAndTheShift() throws {
        TestEngine.inProcess()
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let page = try XCTUnwrap(engine.makePage())
        let path = try twoBoxPage()
        XCTAssertTrue(page.loadFile(path).ok, "the local page loads")
        page.setViewport(width: 400, height: 240, scale: 2)

        // The frame the viewport change painted is the whole surface, at 2x.
        let first = page.damage()
        XCTAssertEqual(first.rects.count, 1, "a full frame is one rect")
        XCTAssertEqual(first.rects[0].x, 0)
        XCTAssertEqual(first.rects[0].y, 0)
        XCTAssertEqual(first.rects[0].width, page.pixelWidth, "device pixels, not points")
        XCTAssertEqual(first.rects[0].height, page.pixelHeight)
        XCTAssertEqual(first.shift, 0, "a repaint does not scroll")

        // One 40x40 box at x=20 CSS turns blue. At 2x its device rect is 40..120,
        // and it is smaller than the surface: a points/device mix-up would put
        // it at half the offset, around 20.
        _ = page.evalString("document.getElementById('a').style.background = '#0000ff'")
        // `evalString` runs the script and answers it; the frame it changed is
        // painted by `render`.
        page.render()
        let after = page.damage()
        XCTAssertEqual(after.rects.count, 1, "one box changed")
        let rect = after.rects[0]
        XCTAssertLessThan(rect.width, page.pixelWidth, "the damage is the box, not the surface")
        // The engine widens a damage rect by two device pixels for a rounded
        // corner or a blurred shadow, so the left edge lands just before 40.
        XCTAssertGreaterThanOrEqual(rect.x, 30, "the box starts near 40 device pixels, not 20")
        XCTAssertLessThanOrEqual(rect.x, 40, "and not inside the box")
        XCTAssertGreaterThanOrEqual(Int(rect.x) + Int(rect.width), 118, "and covers its width")
        XCTAssertEqual(after.shift, 0, "a mutation does not scroll")
    }
}
