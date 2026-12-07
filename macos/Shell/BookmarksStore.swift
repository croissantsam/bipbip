// BookmarksStore.swift — the shell's persistent bookmark list.
//
// The list is the one the Signets menu shows. It lives in Application Support
// as JSON, written atomically: a crash or a full disk leaves either the old
// file or the new one, never a half-written one. A missing file is an empty
// list and an unreadable one is an empty list plus a reported error, so a
// damaged file never stops the browser from starting.
//
// The engine keeps its own in-memory bookmark list behind the C ABI
// (`sf_engine_bookmarks_json`, `sf_engine_remove_bookmark`); that list belongs
// to the engine's lifetime, and this store is what survives a relaunch.

import Foundation

/// One bookmark: the title the page had when it was saved, its URL, and the id
/// the menu names it by.
struct Bookmark: Codable, Equatable {
    let id: Int
    var title: String
    var url: String
}

/// What the store refuses.
enum BookmarksStoreError: LocalizedError, Equatable {
    /// A bookmark needs somewhere to point.
    case emptyURL
    /// No bookmark carries that id (the caller's list is out of date).
    case noSuchBookmark(Int)

    var errorDescription: String? {
        switch self {
        case .emptyURL: return "the page has no address"
        case .noSuchBookmark(let id): return "no bookmark with id \(id)"
        }
    }
}

final class BookmarksStore {
    /// Where the list lives: `~/Library/Application Support/SwiftForge/bookmarks.json`.
    static var defaultFileURL: URL {
        let base = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory())
                .appendingPathComponent("Library", isDirectory: true)
                .appendingPathComponent("Application Support", isDirectory: true)
        return base
            .appendingPathComponent("SwiftForge", isDirectory: true)
            .appendingPathComponent("bookmarks.json")
    }

    /// The file's shape: the list, plus the id source, so ids stay monotonic
    /// across launches and a removed bookmark's id is never handed out again.
    private struct File: Codable {
        var nextID: Int
        var bookmarks: [Bookmark]
    }

    private(set) var bookmarks: [Bookmark]
    /// Why the file could not be read, when it could not be. Reported, not
    /// fatal: the store is empty and the app keeps going.
    private(set) var loadError: String?
    let fileURL: URL
    private var nextID: Int

    init(fileURL: URL = BookmarksStore.defaultFileURL) {
        self.fileURL = fileURL
        self.bookmarks = []
        self.nextID = 1
        load()
    }

    /// The bookmark saved for exactly this URL, if any.
    func bookmark(forURL url: String) -> Bookmark? {
        bookmarks.first { $0.url == url }
    }

    /// Save a page. The file is written before the in-memory list changes, so a
    /// failed write leaves the store as it was and reports the error.
    @discardableResult
    func add(title: String, url: String) throws -> Bookmark {
        guard !url.isEmpty else { throw BookmarksStoreError.emptyURL }
        let bookmark = Bookmark(
            id: nextID,
            title: title.isEmpty ? url : title,
            url: url
        )
        var list = bookmarks
        list.append(bookmark)
        try write(list, nextID: nextID + 1)
        bookmarks = list
        nextID += 1
        return bookmark
    }

    /// Remove one bookmark, again persisting before the list in memory changes.
    func remove(id: Int) throws {
        var list = bookmarks
        guard let index = list.firstIndex(where: { $0.id == id }) else {
            throw BookmarksStoreError.noSuchBookmark(id)
        }
        list.remove(at: index)
        try write(list, nextID: nextID)
        bookmarks = list
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { return }
        do {
            let data = try Data(contentsOf: fileURL)
            let file = try JSONDecoder().decode(File.self, from: data)
            bookmarks = file.bookmarks
            // Never re-issue an id the file already lists, whatever `nextID` says.
            nextID = max(file.nextID, (file.bookmarks.map(\.id).max() ?? 0) + 1)
        } catch {
            bookmarks = []
            nextID = 1
            loadError = "Bookmarks could not be read: \(error.localizedDescription)"
        }
    }

    /// Write the list atomically: `Data.write(options: .atomic)` writes a
    /// sibling temporary file and renames it over the old one.
    private func write(_ list: [Bookmark], nextID: Int) throws {
        try FileManager.default.createDirectory(
            at: fileURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(File(nextID: nextID, bookmarks: list))
        try data.write(to: fileURL, options: .atomic)
    }
}
