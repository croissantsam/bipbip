// IMEClientTests.swift — what the input method hands the page surface.
//
// The macOS Japanese input method sends marked text and the commit as an
// `NSAttributedString`, not a `String`. A client that reads only `String` turns
// every keystroke into an empty update, so nothing appears in the page while a
// word is being composed. This test pins both forms.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class IMEClientTests: XCTestCase {
    /// A marked candidate and its commit, both as attributed strings, reach the
    /// composition callback with their text and commit flag intact.
    func testAnAttributedMarkedCandidateReachesThePage() {
        let surface = PageSurfaceView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        var updates: [(text: String, commit: Bool)] = []
        surface.onComposition = { updates.append((text: $0, commit: $1)) }

        let whole = NSRange(location: NSNotFound, length: 0)
        surface.setMarkedText(
            NSAttributedString(string: "にほ"),
            selectedRange: NSRange(location: 0, length: 0),
            replacementRange: whole
        )
        // The candidate is converted: the marked text replaces itself.
        surface.setMarkedText(
            NSAttributedString(string: "日本"),
            selectedRange: NSRange(location: 0, length: 0),
            replacementRange: whole
        )
        // Return commits the candidate.
        surface.insertText(NSAttributedString(string: "日本"), replacementRange: whole)

        XCTAssertEqual(updates.map(\.text), ["にほ", "日本", "日本"])
        XCTAssertEqual(updates.map(\.commit), [false, false, true])
        XCTAssertFalse(surface.hasMarkedText(), "the commit ended the composition")
    }
}
