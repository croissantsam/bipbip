// LoadErrorTests.swift — the controller's failure path, end to end.
//
// A load that cannot read its file must leave the failure surface up with a
// retry; pressing it must re-issue the same request. The test proves the second
// half by creating the file in between: only a real re-issue can then load it.

import Darwin
import XCTest

@testable import SwiftForge

@MainActor
final class LoadErrorTests: XCTestCase {
    private var directory: URL!
    private var file: URL!

    override func setUp() {
        super.setUp()
        TestEngine.inProcess()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-load-error-\(UUID().uuidString)")
        file = directory.appendingPathComponent("page.html")
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    func testAFailedLoadShowsTheErrorAndTryAgainReloadsTheSameFile() async throws {
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let controller = BrowserViewController(
            engine: engine,
            home: file.absoluteString,
            history: temporaryHistoryStore()
        )
        controller.loadViewIfNeeded()

        await Waiting.until {
            if case .failure = controller.overlay.mode { return true }
            return false
        }
        guard case .failure(let message, let canRetry)? = controller.overlay.mode else {
            return XCTFail(
                "the missing file must show a failure, got \(String(describing: controller.overlay.mode))"
            )
        }
        XCTAssertTrue(controller.overlay.isShowing)
        XCTAssertTrue(canRetry, "a load that failed can be retried")
        XCTAssertTrue(message.contains("Could not load the page."), message)
        XCTAssertTrue(message.contains("page.html"), "the engine's reason reaches the surface: \(message)")

        // The same request, now satisfiable.
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try "<html><body><h1>retried</h1></body></html>".write(
            to: file,
            atomically: true,
            encoding: .utf8
        )

        controller.overlay.retryButton.performClick(nil)

        await Waiting.until { (controller.page?.nodeCount ?? 0) > 0 && !controller.overlay.isShowing }
        XCTAssertFalse(controller.overlay.isShowing, "the retry succeeded, so the failure is gone")
        XCTAssertNil(controller.overlay.mode)
        XCTAssertGreaterThan(
            controller.page?.nodeCount ?? 0,
            0,
            "the retried request loaded the file"
        )
    }

    /// A production engine refuses the in-process escape. With no usable
    /// renderer the load fails and the shell shows the error instead of
    /// running the document in the shell process.
    func testAProductionEngineRefusesTheInProcessEscape() async throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try "<html><body><script>document.body.setAttribute('data-ran', 'yes')</script></body></html>"
            .write(to: file, atomically: true, encoding: .utf8)

        let oldRenderer = ProcessInfo.processInfo.environment["SF_RENDERER"]
        let oldBinary = ProcessInfo.processInfo.environment["SF_RENDERER_BIN"]
        func restore() {
            if let oldRenderer {
                oldRenderer.withCString { setenv("SF_RENDERER", $0, 1) }
            } else {
                "SF_RENDERER".withCString { unsetenv($0) }
            }
            if let oldBinary {
                oldBinary.withCString { setenv("SF_RENDERER_BIN", $0, 1) }
            } else {
                "SF_RENDERER_BIN".withCString { unsetenv($0) }
            }
        }

        // A file that exists but cannot be executed: the failure is the spawn,
        // not a renderer that cannot be found.
        "in-process".withCString { setenv("SF_RENDERER", $0, 1) }
        file.path.withCString { setenv("SF_RENDERER_BIN", $0, 1) }
        let engine = Engine(
            userAgent: "SwiftForge/test (Macintosh)",
            diagnostics: false,
            allowInProcess: false
        )
        let controller = BrowserViewController(
            engine: engine,
            home: file.absoluteString,
            history: temporaryHistoryStore()
        )
        controller.loadViewIfNeeded()
        // Restore before awaiting, so no other test can observe this mode.
        restore()
        defer { restore() }

        await Waiting.until {
            if case .failure = controller.overlay.mode { return true }
            return false
        }
        guard case .failure(let message, _)? = controller.overlay.mode else {
            return XCTFail(
                "the missing renderer must fail the load: \(String(describing: controller.overlay.mode))"
            )
        }
        XCTAssertTrue(message.lowercased().contains("renderer"), message)
        XCTAssertEqual(
            controller.page?.nodeCount ?? -1,
            0,
            "the document ran in the shell process"
        )
    }

    func testTheStatusLineCarriesTheRenderersOwnReason() {
        XCTAssertEqual(
            BrowserViewController.crashStatus(
                "renderer exceeded its node limit (40 nodes, limit 15)"
            ),
            "Renderer stopped: renderer exceeded its node limit (40 nodes, limit 15)"
        )
    }

}
