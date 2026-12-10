// BookmarksStoreTests.swift — the bookmark list as a file.
//
// These tests never launch NSApp: the store is plain Foundation, so they only
// read and write a temporary file and are safe to run in any order.

import AppKit
import XCTest

@testable import SwiftForge

final class BookmarksStoreTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-bookmarks-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
        super.tearDown()
    }

    private var fileURL: URL {
        directory.appendingPathComponent("bookmarks.json")
    }

    func testBookmarksRoundTripThroughJSON() throws {
        let store = BookmarksStore(fileURL: fileURL)
        XCTAssertEqual(store.bookmarks, [])
        XCTAssertNil(store.loadError)

        let home = try store.add(title: "Home", url: "https://home.test/")
        let docs = try store.add(title: "Docs", url: "https://docs.test/a?b=1")
        XCTAssertEqual([home.id, docs.id], [1, 2])
        XCTAssertTrue(FileManager.default.fileExists(atPath: fileURL.path))

        // A second store reads the same list back, in order.
        let reopened = BookmarksStore(fileURL: fileURL)
        XCTAssertNil(reopened.loadError)
        XCTAssertEqual(reopened.bookmarks, store.bookmarks)
        XCTAssertEqual(reopened.bookmarks.map(\.title), ["Home", "Docs"])
        XCTAssertEqual(reopened.bookmark(forURL: "https://docs.test/a?b=1")?.id, 2)
        XCTAssertNil(reopened.bookmark(forURL: "https://elsewhere.test/"))

        // Ids continue past the highest saved one, and a removal does not free
        // an id for reuse.
        let third = try reopened.add(title: "Third", url: "https://third.test/")
        XCTAssertEqual(third.id, 3)
        try reopened.remove(id: 2)
        let afterRemoval = BookmarksStore(fileURL: fileURL)
        XCTAssertEqual(afterRemoval.bookmarks.map(\.id), [1, 3])
        let fourth = try afterRemoval.add(title: "Fourth", url: "https://fourth.test/")
        XCTAssertEqual(fourth.id, 4)
    }

    func testAMissingFileIsAnEmptyStore() {
        let store = BookmarksStore(fileURL: fileURL)
        XCTAssertEqual(store.bookmarks, [])
        XCTAssertNil(store.loadError, "a browser with no bookmarks has nothing to report")
    }

    func testACorruptFileIsAnEmptyStoreThatKeepsGoing() throws {
        try "{ this is not JSON".write(to: fileURL, atomically: true, encoding: .utf8)

        let store = BookmarksStore(fileURL: fileURL)
        XCTAssertEqual(store.bookmarks, [], "a damaged file does not crash the shell")
        XCTAssertNotNil(store.loadError, "the damage is reported, not swallowed")

        // The store still works: the next save replaces the damaged file.
        XCTAssertNoThrow(try store.add(title: "Home", url: "https://home.test/"))
        XCTAssertEqual(BookmarksStore(fileURL: fileURL).bookmarks.map(\.title), ["Home"])
    }

    func testAFailedWriteIsReportedAndLeavesTheListAlone() throws {
        // A regular file where the bookmark directory should be: creating the
        // directory (and so the write) must fail.
        let blocker = directory.appendingPathComponent("blocker")
        try "not a directory".write(to: blocker, atomically: true, encoding: .utf8)
        let store = BookmarksStore(fileURL: blocker.appendingPathComponent("bookmarks.json"))

        XCTAssertThrowsError(try store.add(title: "Home", url: "https://home.test/")) { error in
            XCTAssertFalse(error.localizedDescription.isEmpty)
        }
        XCTAssertEqual(store.bookmarks, [], "a failed write does not add to the list")
    }

    func testAnEmptyTitleFallsBackToTheURL() throws {
        let store = BookmarksStore(fileURL: fileURL)
        let bookmark = try store.add(title: "", url: "https://untitled.test/")
        XCTAssertEqual(bookmark.title, "https://untitled.test/")
    }

    func testABookmarkNeedsAnAddress() {
        let store = BookmarksStore(fileURL: fileURL)
        XCTAssertThrowsError(try store.add(title: "Nothing", url: "")) { error in
            XCTAssertEqual(error as? BookmarksStoreError, .emptyURL)
        }
        XCTAssertEqual(store.bookmarks, [])
    }

    func testRemovingAnUnknownIdIsAnError() {
        let store = BookmarksStore(fileURL: fileURL)
        XCTAssertThrowsError(try store.remove(id: 42)) { error in
            XCTAssertEqual(error as? BookmarksStoreError, .noSuchBookmark(42))
        }
    }
}

/// The Signets commands without a page: nothing to bookmark, so they are greyed.
@MainActor
final class BookmarkCommandTests: XCTestCase {
    func testTheBookmarkCommandsAreGreyedOutWithoutAPage() {
        TestEngine.inProcess()
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let store = BookmarksStore(
            fileURL: URL(fileURLWithPath: NSTemporaryDirectory())
                .appendingPathComponent("sf-bookmark-commands-\(UUID().uuidString)")
                .appendingPathComponent("bookmarks.json")
        )
        let controller = BrowserViewController(
            engine: engine,
            home: "https://home.test/",
            bookmarks: store,
            history: temporaryHistoryStore()
        )
        XCTAssertNil(controller.page, "no tab was opened, so there is no page")

        let add = NSMenuItem(
            title: "Ajouter la page courante",
            action: #selector(BrowserViewController.addBookmark(_:)),
            keyEquivalent: ""
        )
        XCTAssertFalse(controller.validateMenuItem(add), "adding needs a page")

        let remove = NSMenuItem(
            title: "Supprimer le signet de la page courante",
            action: #selector(BrowserViewController.removeBookmarkForCurrentPage(_:)),
            keyEquivalent: ""
        )
        XCTAssertFalse(controller.validateMenuItem(remove), "removing needs the page to be bookmarked")
    }
}
