// WindowTitle.swift — what the window and its tabs are called.
//
// The page owns its title, but a document can be untitled or blank: the caption
// then says where the document came from, and only then the app's name. Free of
// AppKit so the test target compiles it on its own.

import Foundation

enum WindowTitle {
    /// What the window says when nothing better is known.
    static let fallback = "SwiftForge"

    /// The caption for a document: its title, else the host it came from, else
    /// the file's name, else [`fallback`]. An empty title means "none".
    static func forDocument(title: String, url: String) -> String {
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        if !title.isEmpty { return title }
        guard let parsed = URL(string: url) else { return fallback }
        if let host = parsed.host, !host.isEmpty { return host }
        // A local document is known by its file name; `about:blank` and friends
        // have neither a host nor a file, so they get the app's name.
        if parsed.isFileURL, !parsed.lastPathComponent.isEmpty {
            return parsed.lastPathComponent
        }
        return fallback
    }

    /// The tab strip's label: the document's caption, shortened to `limit`
    /// characters so one long `<title>` cannot widen its tab without bound.
    static func tabLabel(title: String, url: String, limit: Int = 24) -> String {
        let caption = forDocument(title: title, url: url)
        guard caption.count > limit else { return caption }
        let stem = caption.prefix(limit - 1).trimmingCharacters(in: .whitespaces)
        return stem + "…"
    }
}
