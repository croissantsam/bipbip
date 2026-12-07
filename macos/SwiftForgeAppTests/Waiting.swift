// Waiting.swift — waiting for work that finishes off the test's thread.
//
// The engine does its work on its own thread and reports back through the main
// queue, so a test that suspends lets that queue run.

import Darwin
import Foundation
import XCTest

/// The app tests run the in-process engine; production requires a renderer
/// process. Tests that need the production failure path override this.
enum TestEngine {
    static func inProcess() {
        "in-process".withCString { setenv("SF_RENDERER", $0, 1) }
    }
}

@MainActor
enum Waiting {
    /// Wait for `condition`, failing the test at the line that asked for it when
    /// the deadline passes: a state that never arrives is then reported where it
    /// stalled, instead of by whatever assertion happens to run next.
    static func until(
        _ condition: () -> Bool,
        timeout: TimeInterval = 5,
        file: StaticString = #filePath,
        line: UInt = #line
    ) async {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition() && Date() < deadline {
            try? await Task.sleep(nanoseconds: 10_000_000)
        }
        if !condition() {
            XCTFail("the awaited state did not arrive within \(timeout) s", file: file, line: line)
        }
    }
}
