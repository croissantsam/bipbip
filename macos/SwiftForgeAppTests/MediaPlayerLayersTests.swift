// MediaPlayerLayersTests.swift — where the platform player sits on the page.
//
// The engine lays a `<video>` out in viewport pixels with y growing downwards;
// the page view is unflipped and can show the frame at another scale. These
// tests pin the box the layer lands on, so a video is never painted somewhere
// other than its own rectangle (ADR 0066).

import AVFoundation
import CoreGraphics
import XCTest

final class MediaPlayerLayersTests: XCTestCase {
    /// The exact element the engine reported for the test page: 640x360 at
    /// (20, 81.2) in a 1280x677 frame.
    private func video(
        node: UInt32 = 16,
        rect: CGRect = CGRect(x: 20, y: 81.2, width: 640, height: 360),
        muted: Bool = false,
        volume: Double = 1,
        objectFit: String = "fill",
        pictureInPicture: Bool = false
    ) -> MediaElement {
        MediaElement(
            node: node,
            tag: "video",
            url: "https://a.test/clip.mp4",
            rect: rect,
            objectFit: objectFit,
            paused: false,
            muted: muted,
            volume: volume,
            time: 1.5,
            duration: 4,
            naturalWidth: 640,
            naturalHeight: 360,
            ready: true,
            pictureInPicture: pictureInPicture,
            needsPicture: false
        )
    }

    func testTheLayerSitsOnTheSnapshotBoxWithYFlipped() throws {
        let layers = MediaPlayerLayers()
        layers.present(
            [video()],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )

        let frame = try XCTUnwrap(layers.layerFrame(16), "no layer for the video")
        XCTAssertEqual(frame.minX, 20, accuracy: 0.01)
        // The engine's box ends at y = 81.2 + 360 = 441.2 from the top; the view
        // is unflipped, so that edge lands 441.2 points above its bottom.
        XCTAssertEqual(frame.minY, 677 - 441.2, accuracy: 0.01)
        XCTAssertEqual(frame.width, 640, accuracy: 0.01)
        XCTAssertEqual(frame.height, 360, accuracy: 0.01)
    }

    func testAHalfSizeViewScalesTheBoxAndKeepsTheFlip() throws {
        let layers = MediaPlayerLayers()
        layers.present(
            [video()],
            in: CGRect(x: 0, y: 0, width: 640, height: 338.5),
            engineSize: CGSize(width: 1280, height: 677)
        )

        let frame = try XCTUnwrap(layers.layerFrame(16))
        XCTAssertEqual(frame.minX, 10, accuracy: 0.01)
        XCTAssertEqual(frame.minY, 338.5 - 441.2 / 2, accuracy: 0.01)
        XCTAssertEqual(frame.width, 320, accuracy: 0.01)
        XCTAssertEqual(frame.height, 180, accuracy: 0.01)
    }

    func testObjectFitCoverFillsTheBoxWithoutBars() {
        let element = video(objectFit: "cover")
        XCTAssertEqual(MediaPlayerLayers.gravity(for: element), .resizeAspectFill)
        XCTAssertEqual(MediaPlayerLayers.gravity(for: video()), .resize, "fill stretches")
        XCTAssertEqual(
            MediaPlayerLayers.gravity(for: video(objectFit: "contain")),
            .resizeAspect,
            "contain keeps the aspect ratio and leaves bars"
        )
    }

    func testObjectFitNoneKeepsTheNaturalSizeCentred() {
        let element = video(objectFit: "none")
        // A 640x360 picture in a 300x150 box, at half scale: the layer takes the
        // picture's own size, centred, and the page clips it.
        let box = MediaPlayerLayers.layerBox(
            for: element,
            in: CGRect(x: 0, y: 0, width: 640, height: 400),
            scale: 0.5
        )
        XCTAssertEqual(box.width, 320, accuracy: 0.01)
        XCTAssertEqual(box.height, 180, accuracy: 0.01)
        XCTAssertEqual(box.minX, 10 + (320 - 320) / 2, accuracy: 0.01)
    }

    func testAMutedVideoPlaysNoSound() throws {
        let layers = MediaPlayerLayers()
        layers.present(
            [video(muted: true)],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )

        let sound = try XCTUnwrap(layers.sound(16), "no player for the video")
        XCTAssertTrue(sound.muted, "a page that mutes its video must be silent")
    }

    func testThePageVolumeReachesThePlayer() throws {
        let layers = MediaPlayerLayers()
        layers.present(
            [video(volume: 0.25)],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )

        let sound = try XCTUnwrap(layers.sound(16))
        XCTAssertFalse(sound.muted)
        XCTAssertEqual(sound.volume, 0.25, accuracy: 0.001, "the gain is the element's")
    }

    func testARemoteCommandMovesThePlayerAndTellsThePage() {
        let layers = MediaPlayerLayers()
        layers.present(
            [video()],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )
        var seen: [(UInt32, String, Double)] = []
        layers.onCommand = { seen.append(($0, $1, $2)) }

        // What the Mac's play/pause key does.
        layers.remoteCommand("pause")
        XCTAssertEqual(seen.count, 1, "the page must hear the pause too")
        XCTAssertEqual(seen.first?.0, 16)
        XCTAssertEqual(seen.first?.1, "pause")

        layers.remoteCommand("seek", value: 2)
        XCTAssertEqual(seen.last?.1, "seek")
        XCTAssertEqual(seen.last?.2, 2)
    }

    func testAnElementTheFrameNoLongerReportsLosesItsLayer() {
        let layers = MediaPlayerLayers()
        layers.present(
            [video()],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )
        XCTAssertNotNil(layers.layerFrame(16))

        // The page removed the video: the next frame reports nothing, and the
        // picture must not stay behind.
        layers.present(
            [],
            in: CGRect(x: 0, y: 0, width: 1280, height: 677),
            engineSize: CGSize(width: 1280, height: 677)
        )
        XCTAssertNil(layers.layerFrame(16))
    }
}
