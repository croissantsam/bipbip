// FrameClockTests.swift — the display link's coalescing rule (ADR 0055 D1).
//
// The link fires on its own thread and the frame runs on the main thread. A
// refresh during a slow frame must not start a second frame: it would paint the
// same picture twice and push the next refresh further behind.

import XCTest

@testable import SwiftForge

@MainActor
final class FrameClockTests: XCTestCase {
    func testASecondTickIsDroppedWhileAFrameRuns() {
        let clock = FrameClock()
        var frames = 0
        clock.pageIsDue = { _ in true }
        clock.drawFrame = { _ in
            frames += 1
            if frames == 1 {
                // The refresh that arrives while this frame is still running.
                clock.tick()
            }
        }

        clock.tick()

        XCTAssertEqual(frames, 1, "one refresh draws one frame")
        XCTAssertEqual(clock.droppedTicks, 1, "the tick during the frame is dropped")
        XCTAssertEqual(clock.framesDrawn, 1)
    }

    /// A link that does not start freezes every animation on the window and
    /// shows nothing else. The clock must say so, or the shell has no symptom to
    /// report.
    func testAFailedDisplayLinkIsReportedAndDoesNotClaimToRun() {
        let clock = FrameClock()

        let started = clock.start { _ in kCVReturnError }

        XCTAssertFalse(started)
        XCTAssertFalse(clock.isRunning, "no link, no ticks")
        let message = clock.startError ?? ""
        XCTAssertTrue(
            message.contains("CVReturn \(kCVReturnError)"),
            "the message names the CoreVideo code: got \(message)"
        )
    }
}
