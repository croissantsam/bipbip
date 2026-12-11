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
        rect: CGRect = CGRect(x: 20, y: 81.2, width: 640, height: 360)
    ) -> MediaElement {
        MediaElement(
            node: node,
            tag: "video",
            url: "https://a.test/clip.mp4",
            rect: rect,
            paused: false,
            time: 1.5,
            duration: 4,
            naturalWidth: 640,
            naturalHeight: 360,
            ready: true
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
