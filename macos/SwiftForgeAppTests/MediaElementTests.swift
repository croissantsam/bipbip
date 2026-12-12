// MediaElementTests.swift — the engine's media snapshot, as the shell reads it.
//
// These tests never launch NSApp: the model is plain Foundation plus CoreGraphics,
// so they check that the resolved URL, the box and the playhead survive the trip
// from the engine, and that a snapshot the player cannot use answers nothing.

import CoreGraphics
import XCTest

final class MediaElementTests: XCTestCase {
    /// The exact shape `InteractivePage::media_json` writes for one video.
    private let video = """
    {"elements":[{"node":4,"tag":"video","url":"https://a.test/clip.mp4",
     "rect":{"x":10,"y":20,"width":320,"height":240},
     "paused":false,"muted":false,"volume":1,
     "time":1.5,"duration":4,"width":640,"height":360,"ready":true}]}
    """

    func testTheSnapshotCarriesAResolvedURLABoxAndItsPlayhead() throws {
        let elements = MediaElement.parse(video)
        let element = try XCTUnwrap(elements.first)
        XCTAssertEqual(elements.count, 1)
        XCTAssertEqual(element.node, 4)
        XCTAssertEqual(element.tag, "video")
        XCTAssertEqual(element.url, "https://a.test/clip.mp4", "the URL is the resolved one")
        XCTAssertEqual(element.rect, CGRect(x: 10, y: 20, width: 320, height: 240))
        XCTAssertFalse(element.paused)
        XCTAssertEqual(element.time, 1.5)
        XCTAssertEqual(element.duration, 4)
        XCTAssertEqual(element.naturalWidth, 640, "the picture size is the container's")
        XCTAssertEqual(element.naturalHeight, 360)
        XCTAssertTrue(element.ready)
        XCTAssertEqual(element.playableURL?.absoluteString, "https://a.test/clip.mp4")
        XCTAssertFalse(element.muted, "the page did not mute this one")
        XCTAssertEqual(element.volume, 1, "the element's gain is in the snapshot")
    }

    func testAnElementWithNoReadySourceIsNotPlayableByTheShell() throws {
        let json = """
        {"elements":[{"node":7,"tag":"video","url":"https://a.test/clip.mp4",
         "rect":{"x":0,"y":0,"width":300,"height":150},
         "paused":true,"time":0,"duration":0,"width":0,"height":0,"ready":false}]}
        """
        let element = try XCTUnwrap(MediaElement.parse(json).first)
        XCTAssertFalse(element.ready, "the engine has no source to give the player")
    }

    func testADataURLIsLeftToTheEngine() throws {
        let json = """
        {"elements":[{"node":9,"tag":"video","url":"data:video/mp4;base64,AAAA",
         "rect":{"x":0,"y":0,"width":64,"height":64},
         "paused":true,"time":0,"duration":1,"width":64,"height":64,"ready":true}]}
        """
        let element = try XCTUnwrap(MediaElement.parse(json).first)
        XCTAssertNil(element.playableURL, "AVPlayer opens no data: URL")
    }

    func testTheSnapshotCarriesThePagesMuteAndVolume() throws {
        let json = """
        {"elements":[{"node":5,"tag":"video","url":"https://a.test/clip.mp4",
         "rect":{"x":0,"y":0,"width":300,"height":150},
         "paused":true,"muted":true,"volume":0.4,"time":0,"duration":3,
         "width":320,"height":180,"ready":true}]}
        """
        let element = try XCTUnwrap(MediaElement.parse(json).first)
        XCTAssertTrue(element.muted)
        XCTAssertEqual(element.volume, 0.4, accuracy: 0.001)
    }

    func testTheSnapshotCarriesThePagesPictureInPictureRequest() throws {
        let json = """
        {"elements":[{"node":6,"tag":"video","url":"https://a.test/clip.mp4",
         "rect":{"x":0,"y":0,"width":300,"height":150},
         "paused":false,"muted":false,"volume":1,"time":0,"duration":3,
         "width":320,"height":180,"ready":true,"pictureInPicture":true}]}
        """
        let element = try XCTUnwrap(MediaElement.parse(json).first)
        XCTAssertTrue(element.pictureInPicture, "the shell opens the window the page asked for")
        XCTAssertFalse(
            try XCTUnwrap(
                MediaElement.parse(
                    """
                    {"elements":[{"node":6,"tag":"video","url":"https://a.test/clip.mp4",
                     "rect":{"x":0,"y":0,"width":300,"height":150},
                     "paused":false,"time":0,"duration":3,
                     "width":320,"height":180,"ready":true}]}
                    """
                ).first
            ).pictureInPicture,
            "a snapshot with no request must not claim one"
        )
    }

    /// A page that captures the element asks for its picture, and the shell
    /// reads that from the same snapshot it places the player on (ADR 0077).
    func testTheSnapshotSaysWhetherThePageReadsThePicture() throws {
        let asked = """
        {"elements":[{"node":8,"tag":"video","url":"https://a.test/clip.mp4",
         "rect":{"x":0,"y":0,"width":64,"height":64},
         "paused":true,"time":0,"duration":1,"width":64,"height":64,"ready":true,
         "needsPicture":true}]}
        """
        let element = try XCTUnwrap(MediaElement.parse(asked).first)
        XCTAssertTrue(element.needsPicture, "the shell lends the picture the page reads")
        XCTAssertFalse(
            try XCTUnwrap(MediaElement.parse(video).first).needsPicture,
            "a page that reads nothing costs no copy"
        )
    }

    func testAMissingOrBrokenSnapshotAnswersNoElements() {
        XCTAssertTrue(MediaElement.parse(nil).isEmpty)
        XCTAssertTrue(MediaElement.parse("not json").isEmpty)
        XCTAssertTrue(MediaElement.parse("{\"elements\":[]}").isEmpty)
        XCTAssertTrue(
            MediaElement.parse("{\"elements\":[{\"tag\":\"video\"}]}").isEmpty,
            "an element with no node cannot be placed"
        )
    }
}
