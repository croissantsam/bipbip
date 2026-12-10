// TestHistory.swift — a history store that lives in the temporary folder.
//
// The app records a visit when a load settles, so a controller built in a test
// would otherwise write to the user's own
// `~/Library/Application Support/SwiftForge/history.json`. Every test that builds
// a controller asks for this store instead: the rule under test is the same, and
// the user's history is left alone.

import Foundation

@testable import SwiftForge

/// A fresh, empty history in the temporary folder. The file is not created
/// until the first visit, and the folder is removed when the store is dropped.
func temporaryHistoryStore() -> HistoryStore {
    let directory = URL(fileURLWithPath: NSTemporaryDirectory())
        .appendingPathComponent("sf-history-\(UUID().uuidString)", isDirectory: true)
    return HistoryStore(fileURL: directory.appendingPathComponent("history.json"))
}
