// NowPlayingTests.swift — what the Mac's Now Playing panel reads.
//
// ADR 0066 puts the page's transport on the platform player, and the panel is
// one of that player's services. These tests pin the dictionary the panel gets,
// so a paused video never shows as playing and a page's length is the
// element's, not a guess.

import MediaPlayer
import XCTest

final class NowPlayingTests: XCTestCase {
    func testThePanelShowsTheTitleTheLengthAndThePlayhead() throws {
        let info = NowPlayingController.info(
            title: "SwiftForge video",
            duration: 4,
            position: 1.5,
            rate: 1
        )
        XCTAssertEqual(info[MPMediaItemPropertyTitle] as? String, "SwiftForge video")
        XCTAssertEqual(info[MPMediaItemPropertyPlaybackDuration] as? Double, 4)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double, 1.5)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyPlaybackRate] as? Double, 1)
        XCTAssertEqual(
            (info[MPNowPlayingInfoPropertyMediaType] as? NSNumber)?.uintValue,
            MPNowPlayingInfoMediaType.video.rawValue,
            "a video element shows as video in Control Center"
        )
    }

    func testAPausedVideoReportsNoRate() throws {
        let info = NowPlayingController.info(title: "Page", duration: 2, position: 0.5, rate: 0)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyPlaybackRate] as? Double, 0)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double, 0.5)
    }

    func testARemoteCommandKeepsTheTransportNames() {
        let controller = NowPlayingController()
        var seen: [(String, Double)] = []
        controller.onCommand = { seen.append(($0, $1)) }
        controller.handleRemote("play", 0)
        controller.handleRemote("pause", 0)
        controller.handleRemote("seek", 2.5)
        XCTAssertEqual(seen.map(\.0), ["play", "pause", "seek"])
        XCTAssertEqual(seen.last?.1, 2.5, "a seek carries the panel's position")
    }

    func testAnUntitledPageStillPublishesItsLength() {
        let info = NowPlayingController.info(title: "", duration: 1, position: 0, rate: 1)
        XCTAssertNil(info[MPMediaItemPropertyTitle], "no name is better than an empty one")
        XCTAssertEqual(info[MPMediaItemPropertyPlaybackDuration] as? Double, 1)
    }
}
