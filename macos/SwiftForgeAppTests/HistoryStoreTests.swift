// HistoryStoreTests.swift — the visit list as a file.
//
// These tests never launch NSApp: the store is plain Foundation, so they write a
// temporary file and check what the history view will read back.

import XCTest

@testable import SwiftForge

final class HistoryStoreTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-history-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: directory)
    }

    func testAHistoryListsAPageOnceWithItsLastVisit() throws {
        let file = directory.appendingPathComponent("history.json")
        let store = HistoryStore(fileURL: file)
        let first = Date(timeIntervalSince1970: 1_000)
        let second = Date(timeIntervalSince1970: 2_000)

        try store.record(url: "https://a.test/", title: "A", at: first)
        try store.record(url: "https://b.test/", title: "B", at: second)
        let last = second.addingTimeInterval(10)
        try store.record(url: "https://a.test/", title: "A again", at: last)

        XCTAssertEqual(store.entries.count, 2, "a page is listed once, not once per visit")
        let page = try XCTUnwrap(store.entries.first)
        XCTAssertEqual(page.url, "https://a.test/", "the newest visit is first")
        XCTAssertEqual(page.visits, 2)
        XCTAssertEqual(page.title, "A again", "the latest title wins")
        XCTAssertEqual(page.lastVisit, last)
        XCTAssertEqual(store.entries[1].url, "https://b.test/")

        let reopened = HistoryStore(fileURL: file)
        XCTAssertEqual(reopened.entries, store.entries, "the list survives a restart")
        XCTAssertNil(reopened.loadError)
    }

    func testAVisitNeedsAnAddress() {
        let store = HistoryStore(fileURL: directory.appendingPathComponent("history.json"))
        XCTAssertThrowsError(try store.record(url: "", title: "Nowhere"))
        XCTAssertTrue(store.entries.isEmpty)
    }

    func testAnUnreadableFileIsAnEmptyHistoryAndAReportedError() throws {
        let file = directory.appendingPathComponent("history.json")
        try Data("not json".utf8).write(to: file)
        let store = HistoryStore(fileURL: file)
        XCTAssertTrue(store.entries.isEmpty)
        XCTAssertNotNil(store.loadError)
    }

    func testClearingForgetsEveryVisit() throws {
        let file = directory.appendingPathComponent("history.json")
        let store = HistoryStore(fileURL: file)
        try store.record(url: "https://a.test/", title: "A")
        try store.clear()
        XCTAssertTrue(store.entries.isEmpty)
        XCTAssertTrue(HistoryStore(fileURL: file).entries.isEmpty)
    }
}
