// FindMatches.swift — the engine's find results, as the shell reads them.
//
// The engine searches the text the page actually paints and answers one JSON
// object: the query, which match is current, and every match with the rectangle
// its glyphs occupy. This file is the shell's side of that contract, and the
// model the find bar drives: which match is current, what "next" does, and where
// the highlight goes.
//
// Kept free of AppKit so the unit-test target compiles it on its own.

import CoreGraphics
import Foundation

/// One occurrence of the query in the painted text.
struct FindMatch: Equatable {
    /// Where the glyphs are, in the page's own coordinates (CSS pixels, y grows
    /// downwards), before any scroll.
    let rect: CGRect
    /// The text as the page spells it, which may differ in case from the query.
    let text: String
}

/// The matches of one query, and which of them is current.
struct FindResults: Equatable {
    let query: String
    /// Every match, in reading order: top to bottom, then left to right.
    let matches: [FindMatch]
    /// Which match is current, the one the find bar highlights most strongly.
    private(set) var index: Int

    init(query: String, matches: [FindMatch], index: Int = 0) {
        self.query = query
        self.matches = matches
        self.index = matches.isEmpty ? 0 : min(max(0, index), matches.count - 1)
    }

    /// Parse the engine's JSON. `nil` when the string is absent or malformed: a
    /// find bar with no answer must not invent a match.
    static func parse(_ json: String?) -> FindResults? {
        guard let json, let data = json.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let matchesJSON = dict["matches"] as? [[String: Any]]
        else { return nil }
        let matches = matchesJSON.compactMap { entry -> FindMatch? in
            guard let rect = entry["rect"] as? [String: Any] else { return nil }
            func number(_ key: String) -> CGFloat {
                CGFloat((rect[key] as? NSNumber)?.doubleValue ?? 0)
            }
            return FindMatch(
                rect: CGRect(
                    x: number("x"),
                    y: number("y"),
                    width: number("width"),
                    height: number("height")
                ),
                text: entry["text"] as? String ?? ""
            )
        }
        return FindResults(
            query: dict["query"] as? String ?? "",
            matches: matches,
            index: (dict["index"] as? NSNumber)?.intValue ?? 0
        )
    }

    var count: Int { matches.count }

    var isEmpty: Bool { matches.isEmpty }

    /// The current match.
    var active: FindMatch? { matches.indices.contains(index) ? matches[index] : nil }

    /// What the find bar shows: the position, or that nothing matched. Empty
    /// when there is no query at all.
    var summary: String {
        guard !query.isEmpty else { return "" }
        guard !matches.isEmpty else { return "No matches" }
        return "\(index + 1) of \(matches.count)"
    }

    /// The next match, wrapping after the last one, as ⌘G does. It answers nil
    /// only when the query matched nothing.
    @discardableResult
    mutating func next() -> FindMatch? {
        guard !matches.isEmpty else { return nil }
        index = (index + 1) % matches.count
        return active
    }

    /// The previous match, wrapping before the first, as ⇧⌘G does.
    @discardableResult
    mutating func previous() -> FindMatch? {
        guard !matches.isEmpty else { return nil }
        index = index == 0 ? matches.count - 1 : index - 1
        return active
    }

    /// Where the active match is drawn in a page surface's own coordinates.
    ///
    /// The engine's rectangle is in document space with y downwards; the surface
    /// is unflipped (y upwards), so `y` is flipped, and the page's scroll offset
    /// is subtracted first: the shell wants the box a reader sees, not the box
    /// in the document.
    func highlightRect(in surface: CGSize, scrollY: CGFloat) -> CGRect? {
        guard let active, surface.width > 0, surface.height > 0 else { return nil }
        let top = active.rect.minY - scrollY
        return CGRect(
            x: active.rect.minX,
            y: surface.height - top - active.rect.height,
            width: active.rect.width,
            height: active.rect.height
        )
    }

    /// The scroll offset that brings the active match into view, leaving a line
    /// of context above it; nil when nothing matched.
    func scrollToActive(in surface: CGSize, current: CGFloat, contentHeight: CGFloat) -> CGFloat? {
        guard let active, surface.height > 0 else { return nil }
        let top = active.rect.minY
        let bottom = active.rect.maxY
        let visible = current ..< (current + surface.height)
        guard top < visible.lowerBound || bottom > visible.upperBound else { return nil }
        let wanted = max(0, top - surface.height / 4)
        let maxScroll = max(0, contentHeight - surface.height)
        return min(wanted, maxScroll)
    }
}
