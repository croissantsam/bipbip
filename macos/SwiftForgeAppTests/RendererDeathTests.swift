// RendererDeathTests.swift — a dead renderer shows up without being poked.
//
// The shell learns a renderer is gone from `Session::pump`: on the browser side
// of the pipe that is where the child's exit status and the closed pipe are
// read, and where a crash becomes a crash page plus a reason. Loading,
// clicking, scrolling, typing and reloading all pump, so before the idle check
// an idle tab noticed nothing: kill the renderer of a page nobody was touching
// and the status line kept reporting the old state until the user next clicked
// or reloaded. The shell now runs a cheap idle check twice a second
// (`Page.pollIdle`, `BrowserViewController.checkIdleRenderers`), and this test
// is the proof — after the kill it only waits.
//
// Why a SIGKILL aimed at the renderer can take the test host with it:
//
// Killing the renderer is the start of the story, not the end of it. The
// browser still holds that process's stdin, and the next write down it — the
// `CloseTarget`/`Shutdown` the session sends while tearing the dead document
// down — lands on a pipe whose reader is gone. POSIX answers such a write with
// SIGPIPE, and SIGPIPE's default action is to kill the *writer*: the browser,
// which in a unit test is the test host. A Rust binary starts with SIGPIPE
// ignored (its runtime arranges that), which is why cargo tests could always
// kill a renderer; the shell links that same code as a static library into a
// Cocoa process, where nothing ever ignored SIGPIPE. The first run of this
// test therefore died with "test crashed with signal pipe" and xctest reported
// no results at all instead of one failing test. Nothing about XCTest is
// special: the first write after a renderer dies kills a shipped build the same
// way. `swiftforge-ipc` now ignores SIGPIPE before the first pipe
// (`survive_a_dead_peer`), turning that write into EPIPE, so the session
// recovers with a crash page — which this test also proves, by surviving the
// kill at all.
//
// Two guards stay even with that fixed, because the test must never signal
// something it has not identified. It starts a real out-of-process renderer
// (unsetting `SF_RENDERER`, pointing `SF_RENDERER_BIN` at a renderer binary),
// it asks the page which process is rendering it (`Page.rendererPid`, which is
// 0 for the in-process engine the other suites use, so a local page can never
// be mistaken for something to signal), and it asserts the pid is not
// `getpid()` before sending anything. When no renderer binary exists the test
// skips rather than passing vacuously.

import Darwin
import XCTest

@testable import SwiftForge

@MainActor
final class RendererDeathTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-renderer-death-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    /// The renderer the engine would spawn: an explicit `SF_RENDERER_BIN`, then
    /// a cargo build of this tree (fresh against the ABI the test links), then
    /// the app bundle's copy — the same kinds of places `locate_renderer`
    /// searches.
    private static func rendererBinary() -> String? {
        var candidates: [String] = []
        if let configured = ProcessInfo.processInfo.environment["SF_RENDERER_BIN"] {
            candidates.append(configured)
        }
        // <repo>/macos/SwiftForgeAppTests/ThisFile.swift → <repo>
        let repo = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        for profile in ["debug", "release"] {
            candidates.append(repo.appendingPathComponent("target/\(profile)/swiftforge-renderer").path)
            candidates.append(
                repo.appendingPathComponent(
                    "target/aarch64-apple-darwin/\(profile)/swiftforge-renderer"
                ).path
            )
        }
        if let resources = Bundle.main.resourcePath {
            candidates.append(resources + "/swiftforge-renderer")
        }
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    func testAKilledRendererReachesTheStatusLineWithoutInteraction() async throws {
        guard let renderer = Self.rendererBinary() else {
            throw XCTSkip(
                "no swiftforge-renderer to spawn; build one with "
                    + "`cargo build -p swiftforge-renderer`"
            )
        }
        let document = directory.appendingPathComponent("alive.html")
        try "<html><head><title>Alive</title></head><body><p>alive</p></body></html>"
            .write(to: document, atomically: true, encoding: .utf8)

        // Production layout for this one test: a renderer process, not the
        // in-process engine the other suites use. Restored on the way out so no
        // other test observes this mode.
        let savedRenderer = ProcessInfo.processInfo.environment["SF_RENDERER"]
        let savedBinary = ProcessInfo.processInfo.environment["SF_RENDERER_BIN"]
        func restore() {
            if let savedRenderer {
                savedRenderer.withCString { setenv("SF_RENDERER", $0, 1) }
            } else {
                "SF_RENDERER".withCString { unsetenv($0) }
            }
            if let savedBinary {
                savedBinary.withCString { setenv("SF_RENDERER_BIN", $0, 1) }
            } else {
                "SF_RENDERER_BIN".withCString { unsetenv($0) }
            }
        }
        defer { restore() }
        "SF_RENDERER".withCString { unsetenv($0) }
        renderer.withCString { setenv("SF_RENDERER_BIN", $0, 1) }

        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let controller = BrowserViewController(
            engine: engine,
            home: document.absoluteString,
            history: temporaryHistoryStore()
        )
        controller.loadViewIfNeeded()

        await Waiting.until {
            controller.page?.isRemote == true && (controller.page?.nodeCount ?? 0) > 0
        }
        guard let page = controller.page, page.isRemote else {
            return XCTFail(
                "the page must run in a renderer process; SF_RENDERER_BIN=\(renderer)"
            )
        }
        XCTAssertFalse(
            controller.currentStatus.contains("Renderer stopped"),
            "the live page has no crash to report: \(controller.currentStatus)"
        )

        let rendererPid = page.rendererPid
        XCTAssertNotEqual(rendererPid, 0, "a remote page names its renderer")
        XCTAssertNotEqual(
            rendererPid,
            UInt32(getpid()),
            "the renderer must be another process, never the test host"
        )

        // The only thing this test does to the browser. No click, no key, no
        // reload, no scroll: everything below is the shell noticing by itself.
        XCTAssertEqual(kill(pid_t(rendererPid), SIGKILL), 0, "kill(2) the renderer")

        await Waiting.until { controller.currentStatus.contains("Renderer stopped:") }

        let status = controller.currentStatus
        // The reason is whichever side of the pipe noticed first — the child's
        // exit status or the closed pipe — and both name the renderer.
        XCTAssertTrue(status.contains("Renderer stopped: renderer"), status)
        XCTAssertNotEqual(
            page.rendererPid,
            rendererPid,
            "the crash page came up in a fresh renderer process"
        )
    }
}
