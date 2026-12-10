// FindBarTests.swift — the engine's find JSON, as the bar reads it.
//
// These tests never launch NSApp and never draw: the model is plain Foundation
// plus CoreGraphics, so they check the parts a reader sees — how many matches
// there are, which one is current, what next and previous wrap to, and where the
// highlight lands once the page is scrolled.

import CoreGraphics
import XCTest

final class FindBarTests: XCTestCase {
    /// The exact shape `Find::to_json` writes for three matches of "ban".
    private let three = """
    {"query":"ban","index":0,"matches":[
      {"rect":{"x":8.00,"y":24.18,"width":27.05,"height":18.84},"text":"ban"},
      {"rect":{"x":65.30,"y":24.18,"width":27.05,"height":18.84},"text":"ban"},
      {"rect":{"x":8.00,"y":900.00,"width":27.05,"height":18.84},"text":"ban"}
    ]}
    """

    func testTheResultCarriesEveryMatchAndTheCurrentOne() throws {
        let results = try XCTUnwrap(FindResults.parse(three))
        XCTAssertEqual(results.query, "ban")
        XCTAssertEqual(results.count, 3)
        XCTAssertEqual(results.summary, "1 of 3")
        XCTAssertEqual(results.active?.text, "ban")
        XCTAssertEqual(results.active?.rect, CGRect(x: 8, y: 24.18, width: 27.05, height: 18.84))
    }

    func testNextAndPreviousWrapAroundTheEnds() throws {
        var results = try XCTUnwrap(FindResults.parse(three))
        XCTAssertEqual(results.next()?.rect.minX, 65.3, "the second match")
        XCTAssertEqual(results.summary, "2 of 3")
        XCTAssertEqual(results.next()?.rect.minY, 900, "the third match")
        XCTAssertEqual(results.next()?.rect.minX, 8, "after the last match it wraps")
        XCTAssertEqual(results.summary, "1 of 3")
        XCTAssertEqual(results.previous()?.rect.minY, 900, "before the first it wraps back")
    }

    func testAQueryWithNoMatchSaysSoAndMarksNothing() throws {
        var empty = try XCTUnwrap(FindResults.parse("{\"query\":\"zzz\",\"index\":0,\"matches\":[]}"))
        XCTAssertTrue(empty.isEmpty)
        XCTAssertEqual(empty.summary, "No matches")
        XCTAssertNil(empty.highlightRect(in: CGSize(width: 600, height: 400), scrollY: 0))
        XCTAssertNil(empty.next(), "nothing to move to")
    }

    func testTheHighlightIsFlippedIntoTheSurfaceAndFollowsTheScroll() throws {
        let results = try XCTUnwrap(FindResults.parse(three))
        let surface = CGSize(width: 600, height: 400)
        // The view is unflipped: a box 24.18 px from the top of the document is
        // 400 - 24.18 - 18.84 from the bottom of the surface.
        let unscrolled = try XCTUnwrap(results.highlightRect(in: surface, scrollY: 0))
        XCTAssertEqual(unscrolled.minY, 400 - 24.18 - 18.84, accuracy: 0.001)
        // Scrolled down by 100, the same box sits 100 px higher in the view.
        let scrolled = try XCTUnwrap(results.highlightRect(in: surface, scrollY: 100))
        XCTAssertEqual(scrolled.minY, unscrolled.minY + 100, accuracy: 0.001)
    }

    func testAMatchBelowTheViewportIsScrolledIntoView() throws {
        var results = try XCTUnwrap(FindResults.parse(three))
        let surface = CGSize(width: 600, height: 400)
        _ = results.next()
        _ = results.next()
        let target = try XCTUnwrap(
            results.scrollToActive(in: surface, current: 0, contentHeight: 2000)
        )
        XCTAssertEqual(target, 900 - 100, accuracy: 0.001, "a quarter viewport of context above")
    }

    func testAMatchAlreadyOnScreenIsNotScrolled() throws {
        let results = try XCTUnwrap(FindResults.parse(three))
        XCTAssertNil(
            results.scrollToActive(in: CGSize(width: 600, height: 400), current: 0, contentHeight: 2000),
            "the first match is already visible"
        )
    }

    func testAMalformedAnswerYieldsNoResult() {
        XCTAssertNil(FindResults.parse(nil))
        XCTAssertNil(FindResults.parse("not json"))
        XCTAssertNil(FindResults.parse("{\"query\":\"ban\"}"), "no matches array is no answer")
    }
}
