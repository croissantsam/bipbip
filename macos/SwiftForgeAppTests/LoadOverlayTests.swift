// LoadOverlayTests.swift — the loading and failure surface.
//
// What each mode shows, which affordances it offers, and that pressing
// "Try Again" reaches the controller's callback.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class LoadOverlayTests: XCTestCase {
    func testItStartsHidden() {
        let overlay = LoadOverlayView()
        XCTAssertFalse(overlay.isShowing)
        XCTAssertNil(overlay.mode)
        XCTAssertTrue(overlay.retryButton.isHidden)
    }

    func testLoadingShowsAMessageAndNoRetryButton() {
        let overlay = LoadOverlayView()
        overlay.mode = .loading("Loading https://example.com…")
        XCTAssertTrue(overlay.isShowing)
        XCTAssertEqual(overlay.mode, .loading("Loading https://example.com…"))
        XCTAssertTrue(overlay.retryButton.isHidden, "there is nothing to retry yet")
    }

    func testFailureOffersTryAgain() {
        let overlay = LoadOverlayView()
        overlay.mode = .failure("Could not load the page.\nERR_NAME_NOT_RESOLVED", canRetry: true)
        XCTAssertTrue(overlay.isShowing)
        XCTAssertEqual(
            overlay.mode,
            .failure("Could not load the page.\nERR_NAME_NOT_RESOLVED", canRetry: true)
        )
        XCTAssertFalse(overlay.retryButton.isHidden)
        XCTAssertEqual(overlay.retryButton.title, "Try Again")
    }

    func testAFailureWithNothingToRetryShowsNoButton() {
        let overlay = LoadOverlayView()
        overlay.mode = .failure("There is no history to go back to.", canRetry: false)
        XCTAssertTrue(overlay.isShowing)
        XCTAssertTrue(overlay.retryButton.isHidden)
    }

    func testPressingTryAgainReportsItOnce() {
        let overlay = LoadOverlayView()
        var retries = 0
        overlay.onRetry = { retries += 1 }
        overlay.mode = .failure("nope", canRetry: true)
        overlay.retryButton.performClick(nil)
        XCTAssertEqual(retries, 1)
    }

    func testClearingTheModeHidesIt() {
        let overlay = LoadOverlayView()
        overlay.mode = .failure("nope", canRetry: true)
        overlay.mode = nil
        XCTAssertFalse(overlay.isShowing)
        XCTAssertNil(overlay.mode)
        XCTAssertTrue(overlay.retryButton.isHidden)
    }
}
