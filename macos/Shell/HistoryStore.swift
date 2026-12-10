// HistoryStore.swift — the pages this browser visited, newest first.
//
// The list is written to Application Support as JSON, atomically, so a crash
// leaves either the old file or the new one. A missing file is an empty history
// and an unreadable one is an empty history plus a reported error, so a damaged
// file never stops the browser from starting.
//
// One page is one entry: a second visit updates its title and its last-visit
// date and counts the visit, which is what the history view lists. The engine
// keeps no copy: nothing in the engine renders or reads a visit.

import Foundation

/// One visited page.
struct HistoryEntry: Codable, Equatable {
    var url: String
    var title: String
    /// How many times the page was visited.
    var visits: Int
    /// The most recent visit, which is also the sort key.
    var lastVisit: Date
}

enum HistoryStoreError: LocalizedError, Equatable {
    /// A visit needs somewhere to point.
    case emptyURL

    var errorDescription: String? {
        switch self {
        case .emptyURL: return "the page has no address"
        }
    }
}

final class HistoryStore {
    /// Where the list lives: `~/Library/Application Support/SwiftForge/history.json`.
    static var defaultFileURL: URL {
        let base = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory())
                .appendingPathComponent("Library", isDirectory: true)
                .appendingPathComponent("Application Support", isDirectory: true)
        return base
            .appendingPathComponent("SwiftForge", isDirectory: true)
            .appendingPathComponent("history.json")
    }

    let fileURL: URL
    /// The list, newest first.
    private(set) var entries: [HistoryEntry]
    /// Why the file could not be read, when it could not be.
    private(set) var loadError: String?

    init(fileURL: URL = HistoryStore.defaultFileURL) {
        self.fileURL = fileURL
        self.entries = []
        load()
    }

    /// Record a visit and return that page's entry. The file is written before
    /// the in-memory list changes, so a failed write leaves the history intact.
    @discardableResult
    func record(url: String, title: String, at date: Date = Date()) throws -> HistoryEntry {
        guard !url.isEmpty else { throw HistoryStoreError.emptyURL }
        var list = entries
        let saved: HistoryEntry
        if let index = list.firstIndex(where: { $0.url == url }) {
            list[index].visits += 1
            list[index].lastVisit = date
            if !title.isEmpty {
                list[index].title = title
            }
            saved = list[index]
        } else {
            let entry = HistoryEntry(
                url: url,
                title: title.isEmpty ? url : title,
                visits: 1,
                lastVisit: date
            )
            list.append(entry)
            saved = entry
        }
        list.sort { $0.lastVisit > $1.lastVisit }
        try write(list)
        entries = list
        return saved
    }

    /// Forget every visit.
    func clear() throws {
        try write([])
        entries = []
    }

    /// The entry for exactly this URL, if the page was visited.
    func entry(forURL url: String) -> HistoryEntry? {
        entries.first { $0.url == url }
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { return }
        do {
            let data = try Data(contentsOf: fileURL)
            let decoder = JSONDecoder()
            decoder.dateDecodingStrategy = .iso8601
            entries = try decoder.decode([HistoryEntry].self, from: data)
            entries.sort { $0.lastVisit > $1.lastVisit }
        } catch {
            entries = []
            loadError = "History could not be read: \(error.localizedDescription)"
        }
    }

    private func write(_ list: [HistoryEntry]) throws {
        try FileManager.default.createDirectory(
            at: fileURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        encoder.dateEncodingStrategy = .iso8601
        let data = try encoder.encode(list)
        try data.write(to: fileURL, options: .atomic)
    }
}
