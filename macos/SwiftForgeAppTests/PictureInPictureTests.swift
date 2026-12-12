// PictureInPictureTests.swift — the page's request, the shell's window.
//
// The engine records `video.requestPictureInPicture()` and reports it in the
// media snapshot; the window is the platform's, on the element's player layer
// (ADR 0068). These tests drive the shell's half with a fake window, so they
// need no window server: one request opens one window, leaving the mode closes
// it, the user's own close goes back to the engine, and an element the shell
// cannot play is refused instead of pretending.

import CoreGraphics
import XCTest

final class PictureInPictureTests: XCTestCase {
    /// A window that records what the shell asked, and can end the way the user
    /// ends one.
    private final class FakeWindow: PictureInPicturePresenting {
        var isActive = false
        var starts = 0
        var stops = 0
        var onEnded: (() -> Void)?

        func start() {
            guard !isActive else { return }
            isActive = true
            starts += 1
        }

        func stop() {
            guard isActive else { return }
            isActive = false
            stops += 1
        }

        /// The user clicked the floating window's close button.
        func closeFromTheUser() {
            isActive = false
            onEnded?()
        }
    }

    private func video(
        node: UInt32 = 16,
        url: String = "https://a.test/clip.mp4",
        pictureInPicture: Bool = false
    ) -> MediaElement {
        MediaElement(
            node: node,
            tag: "video",
            url: url,
            rect: CGRect(x: 20, y: 80, width: 640, height: 360),
            objectFit: "fill",
            paused: false,
            muted: false,
            volume: 1,
            time: 1,
            duration: 4,
            naturalWidth: 640,
            naturalHeight: 360,
            ready: true,
            pictureInPicture: pictureInPicture,
            needsPicture: false
        )
    }

    /// The commands the engine received, without the playhead reports a playing
    /// element sends every frame.
    private func enginesPipExits(_ commands: [(UInt32, String)]) -> [(UInt32, String)] {
        commands.filter { $0.1 == "pip-exit" }
    }

    private func present(_ layers: MediaPlayerLayers, _ element: MediaElement) {
        layers.present(
            [element],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )
    }

    func testARequestOpensOneWindowAndLeavingClosesIt() {
        let layers = MediaPlayerLayers()
        let window = FakeWindow()
        layers.makePictureInPicture = { _, _ in window }

        present(layers, video(pictureInPicture: true))
        XCTAssertEqual(window.starts, 1, "the page's request opens the window")
        XCTAssertTrue(layers.pictureInPictureActive(16))

        // The request stays true across frames: still one window.
        present(layers, video(pictureInPicture: true))
        XCTAssertEqual(window.starts, 1, "a request must not restart the window every frame")

        // The page called `exitPictureInPicture`: the snapshot drops the flag.
        present(layers, video(pictureInPicture: false))
        XCTAssertFalse(layers.pictureInPictureActive(16))
        XCTAssertEqual(window.stops, 1, "the page left, so the window goes")
    }

    func testTheUserClosingTheWindowTellsTheEngine() {
        let layers = MediaPlayerLayers()
        let window = FakeWindow()
        layers.makePictureInPicture = { _, _ in window }
        var commands: [(UInt32, String)] = []
        layers.onCommand = { node, command, _ in commands.append((node, command)) }

        present(layers, video(pictureInPicture: true))
        window.closeFromTheUser()

        let exits = enginesPipExits(commands)
        XCTAssertEqual(exits.count, 1, "the page must leave the mode too")
        XCTAssertEqual(exits.first?.0, 16)
    }

    func testAnElementTheShellCannotPlayRefusesTheRequest() {
        // A `data:` URL has no platform player, so there is no layer to put the
        // window on. The page must not stay in a mode nothing shows.
        let layers = MediaPlayerLayers()
        layers.makePictureInPicture = { _, _ in FakeWindow() }
        var commands: [(UInt32, String)] = []
        layers.onCommand = { node, command, _ in commands.append((node, command)) }

        present(layers, video(url: "data:video/mp4;base64,AAAA", pictureInPicture: true))

        XCTAssertEqual(enginesPipExits(commands).count, 1)
    }

    func testAMachineWithoutTheWindowTellsTheEngineItCouldNotOpenIt() {
        // The factory answers no window: the shell must not pretend.
        let layers = MediaPlayerLayers()
        layers.makePictureInPicture = { _, _ in nil }
        var commands: [(UInt32, String)] = []
        layers.onCommand = { node, command, _ in commands.append((node, command)) }

        present(layers, video(pictureInPicture: true))

        XCTAssertEqual(enginesPipExits(commands).count, 1)
        XCTAssertFalse(layers.pictureInPictureActive(16))
    }

    func testAnElementThePageRemovedLosesItsWindow() {
        let layers = MediaPlayerLayers()
        let window = FakeWindow()
        layers.makePictureInPicture = { _, _ in window }
        present(layers, video(pictureInPicture: true))
        XCTAssertTrue(window.isActive)

        layers.present(
            [],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )
        XCTAssertFalse(
            window.isActive,
            "nothing may keep floating over a page that removed the video"
        )
    }
}
