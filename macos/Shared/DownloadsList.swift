// DownloadsList.swift — the downloads view's rows, and where a file goes.
//
// A download is one row: the file it saves, how many bytes have arrived, and
// whether it finished or failed. The engine reports bytes only (it has no
// content length for a streamed body), so a row shows progress and never a
// made-up percentage.
//
// The destination is picked here rather than in the engine: the shell is the
// side that knows the user's Downloads folder, and two downloads of one name
// must not overwrite each other.

import Foundation

struct DownloadItem: Identifiable, Equatable {
    enum State: Equatable {
        /// Bytes so far; the engine reports no total.
        case running(UInt64)
        /// The file is complete, with this many bytes.
        case finished(UInt64)
        /// Why it failed. A page that needs a session answers with its sign-in
        /// page, and the engine says so rather than saving it as a success.
        case failed(String)
    }

    let id: UUID
    let url: String
    let filename: String
    let path: String
    var state: State

    /// The words the row shows: "12 KB of ?", "12 KB", or the failure.
    var summary: String {
        switch state {
        case .running(let bytes):
            return "\(Self.size(bytes)) — downloading"
        case .finished(let bytes):
            return "\(Self.size(bytes)) — saved to \(path)"
        case .failed(let reason):
            return "Failed: \(reason)"
        }
    }

    var isRunning: Bool {
        if case .running = state { return true }
        return false
    }

    /// Bytes as a reader's units, rounded down: "1.2 MB".
    static func size(_ bytes: UInt64) -> String {
        let units: [(String, Double)] = [
            ("GB", 1_073_741_824),
            ("MB", 1_048_576),
            ("KB", 1_024),
        ]
        for (name, scale) in units where Double(bytes) >= scale {
            return String(format: "%.1f %@", Double(bytes) / scale, name)
        }
        return "\(bytes) bytes"
    }
}

enum DownloadList {
    /// The name to save `url` under: its last path part, or `download` when the
    /// address names none. The query and the fragment are not part of a file
    /// name, and a name with a separator in it cannot leave the directory.
    static func filename(for url: String) -> String {
        guard let parsed = URL(string: url) else { return "download" }
        let last = parsed.lastPathComponent
        // An address that ends at the host has "/" as its last path part, which
        // is a separator, not a name.
        guard !last.isEmpty, last != "/" else { return "download" }
        let cleaned = last.replacingOccurrences(of: "/", with: "_")
        return cleaned.isEmpty ? "download" : cleaned
    }

    /// A path in `directory` that no other file uses: `report.pdf`, then
    /// `report-1.pdf`, `report-2.pdf`. `exists` is passed in so the rule can be
    /// tested without a disk.
    static func destination(
        directory: URL,
        filename: String,
        exists: (URL) -> Bool
    ) -> URL {
        let first = directory.appendingPathComponent(filename)
        guard exists(first) else { return first }
        let name = (filename as NSString).deletingPathExtension
        let ext = (filename as NSString).pathExtension
        var index = 1
        while true {
            let candidate = ext.isEmpty
                ? "\(name)-\(index)"
                : "\(name)-\(index).\(ext)"
            let url = directory.appendingPathComponent(candidate)
            if !exists(url) { return url }
            index += 1
        }
    }

    /// A row for a download that has just started.
    static func item(url: String, path: URL) -> DownloadItem {
        DownloadItem(
            id: UUID(),
            url: url,
            filename: path.lastPathComponent,
            path: path.path,
            state: .running(0)
        )
    }
}
