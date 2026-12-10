// RendererSuspendTests.swift — a renderer that stops reading is delayed, not dead.
//
// A write to a renderer's pipe may neither wait nor kill: the caller is the
// engine thread, with the shell's main thread behind it on `sync`, and the peer
// may be perfectly alive and simply not reading — SIGSTOP, a debugger pause, a
// machine under load. So `swiftforge-ipc` defers what the pipe has no room for
// (`PipeTransport::flush_outbox`) and declares the peer gone only when the OS
// says something about the process itself (a closed pipe). A full pipe is a
// delay, and the shell's idle check carries the backlog out twice a second.
//
// This test proves the shell's side of it with a real renderer process. The
// document handed over below is many pipefuls long, so its frame cannot be
// written while the renderer is frozen: that is exactly the write that used to
// be abandoned after 200 ms — and abandoning it mid-frame means the stream can
// never be resumed, so the page was replaced by a crash screen. The renderer is
// let go a second later, well inside the engine's 20 s hang budget, and the
// document that waited is the one that ends up on screen, in the same process.

import Darwin
import XCTest

@MainActor
final class RendererSuspendTests: XCTestCase {
    private var directory = URL(fileURLWithPath: NSTemporaryDirectory())

    override func setUp() {
        super.setUp()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-renderer-suspend-\(UUID().uuidString)")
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

    /// How long the renderer stays frozen. Long enough that the write is really
    /// blocked (the old rule gave up after 200 ms), short enough to sit well
    /// inside the engine's own 20 s hang budget: this is a pause, not a hang.
    private static let freeze: TimeInterval = 1

    func testASuspendedRendererTakesItsDocumentWhenItResumes() async throws {
        guard let renderer = Self.rendererBinary() else {
            throw XCTSkip(
                "no swiftforge-renderer to spawn; build one with "
                    + "`cargo build -p swiftforge-renderer`"
            )
        }
        let small = directory.appendingPathComponent("small.html")
        try """
            <html><head><title>Small</title></head><body><p>alive</p></body></html>
            """.write(to: small, atomically: true, encoding: .utf8)
        // Two mebibytes of text: its LoadDocument frame is many times the pipe's
        // capacity (64 KiB), so it cannot go out in one write.
        let big = directory.appendingPathComponent("big.html")
        try ("""
            <html><head><title>Big</title></head><body><pre>
            """ + String(repeating: "x", count: 2 * 1024 * 1024) + """
            </pre></body></html>
            """).write(to: big, atomically: true, encoding: .utf8)

        // Production layout for this one test: a renderer process, not the
        // in-process engine the other suites use. Restored on the way out.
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
            home: small.absoluteString,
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
        let rendererPid = page.rendererPid
        XCTAssertNotEqual(rendererPid, 0, "a remote page names its renderer")

        // Freeze the renderer: it stops reading its pipe at once, and the shell
        // has to hold what it wants to send.
        XCTAssertEqual(kill(pid_t(rendererPid), SIGSTOP), 0, "SIGSTOP the renderer")
        defer { kill(pid_t(rendererPid), SIGCONT) }
        DispatchQueue.global().asyncAfter(deadline: .now() + Self.freeze) {
            kill(pid_t(rendererPid), SIGCONT)
        }

        // Hand it a document that cannot fit in the pipe while it is frozen.
        var failure: String?
        var loaded = false
        page.loadFileAsync(big.path) { message in
            failure = message
            loaded = true
        }
        await Waiting.until({ loaded }, timeout: 30)

        // The pause cost the page nothing: the frame waited, then went out.
        XCTAssertNil(failure, "the deferred document was delivered")
        XCTAssertNil(page.crashReason(), "a paused renderer is not a crashed one")
        XCTAssertEqual(page.rendererPid, rendererPid, "no renderer was spawned to replace it")
        XCTAssertFalse(controller.currentStatus.contains("Renderer stopped"))
        XCTAssertEqual(page.title, "Big", "the document that waited is the one showing")
        XCTAssertGreaterThan(page.nodeCount, 0, "the page still has its document")
    }
}
