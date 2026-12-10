// HistoryViewTests.swift — the history sheet's rows.
//
// These tests never launch NSApp: `HistoryList` is plain Foundation, and the
// sheet is only the view of what it returns. They pin the three things a reader
// depends on — newest first, one row per page, and a search that looks at both
// the title and the address.

import XCTest

@testable import SwiftForge

final class HistoryViewTests: XCTestCase {
    private func entry(
        _ url: String,
        _ title: String,
        visits: Int = 1,
        at seconds: TimeInterval
    ) -> HistoryEntry {
        HistoryEntry(
            url: url,
            title: title,
            visits: visits,
            lastVisit: Date(timeIntervalSince1970: seconds)
        )
    }

    func testTheRowsAreNewestFirst() {
        let rows = HistoryList.rows(from: [
            entry("https://old.test/", "Old", at: 1_000),
            entry("https://new.test/", "New", at: 3_000),
            entry("https://middle.test/", "Middle", at: 2_000),
        ])
        XCTAssertEqual(
            rows.map(\.url),
            ["https://new.test/", "https://middle.test/", "https://old.test/"],
            "the newest visit is the first row"
        )
    }

    func testAPageIsOneRowWithItsVisitCount() {
        let rows = HistoryList.rows(from: [
            entry("https://a.test/", "A", visits: 3, at: 5_000),
            entry("https://b.test/", "B", visits: 1, at: 4_000),
        ])
        XCTAssertEqual(rows.first?.visits, 3)
        XCTAssertTrue(
            rows[0].summary.hasPrefix("3 visits"),
            "the row says how often the page was visited: \(rows[0].summary)"
        )
        XCTAssertTrue(
            rows[1].summary.hasPrefix("1 visit"),
            "one visit is singular: \(rows[1].summary)"
        )
    }

    func testTheSearchLooksAtTheTitleAndTheAddress() {
        let entries = [
            entry("https://news.test/tech", "Technology", at: 3_000),
            entry("https://shop.test/", "Basket", at: 2_000),
            entry("https://docs.test/report", "Quarterly report", at: 1_000),
        ]
        XCTAssertEqual(
            HistoryList.rows(from: entries, matching: "report").map(\.url),
            ["https://docs.test/report"],
            "a title match is found"
        )
        XCTAssertEqual(
            HistoryList.rows(from: entries, matching: "SHOP").map(\.url),
            ["https://shop.test/"],
            "the search ignores case and reads the address too"
        )
        XCTAssertEqual(
            HistoryList.rows(from: entries, matching: "  ").count,
            3,
            "a blank search lists everything"
        )
        XCTAssertTrue(
            HistoryList.rows(from: entries, matching: "nothing").isEmpty
        )
    }

    func testARowOpensTheAddressItShows() throws {
        // The sheet hands the row's own address to the controller, which loads it
        // like any navigation: the address is the one the store holds.
        let rows = HistoryList.rows(from: [entry("https://a.test/page", "A", at: 10)])
        let row = try XCTUnwrap(rows.first)
        XCTAssertEqual(row.url, "https://a.test/page")
        XCTAssertEqual(row.title, "A")
    }
}
