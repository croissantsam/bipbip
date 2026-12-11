// MainThreadTests.swift — the main thread never waits for the engine (ADR 0059).
//
// A frame is not a copy: it runs the page, and one Speedometer test step is
// seconds of script. The test holds the engine thread with its own job, so a
// frame or a click asked for on the main thread must be queued, not run. If the
// shell waited, the flag would already be clear and the call would block.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class MainThreadTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        TestEngine.inProcess()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-main-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    private func page(_ name: String, title: String) -> URL {
        let url = directory.appendingPathComponent(name)
        let html = "<html><head><title>\(title)</title></head><body style=\"margin:0\">"
            + "<button id=\"b\" style=\"position:absolute;left:0;top:0;width:100px;height:40px\">"
            + "go</button><div id=\"out\">no</div>"
            + "<script>document.getElementById('b').onclick = () => {"
            + "document.getElementById('out').textContent = 'clicked'; };</script>"
            + "</body></html>"
        try! html.write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    /// A controller in an off-screen window: the surface needs a real viewport.
    private func shown() async -> (BrowserViewController, NSWindow) {
        let url = page("main.html", title: "Main")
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
        await Waiting.until { controller.framesPresented > 0 }
        return (controller, window)
    }

    /// Hold the engine thread with a job of the test's own: a frame asked for
    /// meanwhile cannot run until the gate opens.
    private func holdEngine() -> (busy: DispatchSemaphore, gate: DispatchSemaphore) {
        let busy = DispatchSemaphore(value: 0)
        let gate = DispatchSemaphore(value: 0)
        SFEngineThread.async {
            busy.signal()
            _ = gate.wait(timeout: .now() + 10)
        }
        XCTAssertEqual(busy.wait(timeout: .now() + 5), .success, "the engine thread is held")
        return (busy, gate)
    }

    func testAFrameIsQueuedAndNotAwaitedOnTheMainThread() async {
        let (controller, window) = await shown()
        defer { window.orderOut(nil) }
        let held = holdEngine()

        controller.presentCurrentFrame()
        XCTAssertTrue(
            controller.frameInFlight,
            "the frame job is still queued: the main thread did not wait for it"
        )

        held.gate.signal()
        await Waiting.until { !controller.frameInFlight }
    }

    func testAClickIsQueuedAndNotAwaitedOnTheMainThread() async {
        let (controller, window) = await shown()
        defer { window.orderOut(nil) }
        let before = controller.framesPresented
        let held = holdEngine()

        controller.clickPage(at: NSPoint(x: 20, y: 20), newTab: false)
        XCTAssertFalse(
            controller.frameInFlight,
            "the click job has not run yet: the main thread did not wait for it"
        )

        held.gate.signal()
        await Waiting.until { controller.framesPresented > before }
    }
}
