// HistoryList.swift — the visit list as the history view shows it.
//
// The store keeps the file and the visits; this file turns entries into rows and
// filters them, so the view has nothing to decide. It is free of AppKit so a
// test can pin the order, the visit wording and the search without a window.

import Foundation

/// One line of the history view.
struct HistoryRow: Equatable {
    let url: String
    let title: String
    let visits: Int
    let lastVisit: Date

    /// What the row says under the title: how often, and when last.
    var summary: String {
        let count = visits == 1 ? "1 visit" : "\(visits) visits"
        return "\(count) · \(Self.formatter.string(from: lastVisit))"
    }

    /// A fixed format and the POSIX locale: a history line reads the same on
    /// every machine, and a test can name the day it expects.
    static let formatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "d MMM yyyy, HH:mm"
        return formatter
    }()
}

enum HistoryList {
    /// The rows the view shows, newest first, filtered by `query`.
    ///
    /// An empty query lists everything. The filter is case-insensitive and looks
    /// at the title and the address, which is what a reader searches by.
    static func rows(from entries: [HistoryEntry], matching query: String = "") -> [HistoryRow] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let sorted = entries.sorted { $0.lastVisit > $1.lastVisit }
        let matched = needle.isEmpty
            ? sorted
            : sorted.filter {
                $0.title.lowercased().contains(needle) || $0.url.lowercased().contains(needle)
            }
        return matched.map {
            HistoryRow(url: $0.url, title: $0.title, visits: $0.visits, lastVisit: $0.lastVisit)
        }
    }
}
