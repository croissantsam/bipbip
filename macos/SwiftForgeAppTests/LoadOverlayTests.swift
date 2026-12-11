// LoadOverlayTests.swift — the loading and failure surface.
//
// What each mode shows, which affordances it offers, and that pressing
// "Try Again" reaches the controller's callback. The surface is SwiftUI, so the
// state a reader depends on — the mode, whether it shows, whether it offers a
// retry — is the chrome's model.

import AppKit
import XCTest

@testable import SwiftForge

@MainActor
final class LoadOverlayTests: XCTestCase {
    /// The model owns the mode, so it has to outlive the overlay that reads it.
    private var model: ChromeModel!

    override func setUp() {
        super.setUp()
        model = ChromeModel()
    }

    override func tearDown() {
        model = nil
        super.tearDown()
    }

    func testItStartsHidden() {
        let overlay = model.overlay
        XCTAssertFalse(overlay.isShowing)
        XCTAssertNil(overlay.mode)
        XCTAssertFalse(overlay.canRetry)
    }

    func testLoadingShowsAMessageAndNoRetryButton() {
        let overlay = model.overlay
        overlay.mode = .loading("Loading https://example.com…")
        XCTAssertTrue(overlay.isShowing)
        XCTAssertEqual(overlay.mode, .loading("Loading https://example.com…"))
        XCTAssertFalse(overlay.canRetry, "there is nothing to retry yet")
    }

    func testFailureOffersTryAgain() {
        let overlay = model.overlay
        overlay.mode = .failure("Could not load the page.\nERR_NAME_NOT_RESOLVED", canRetry: true)
        XCTAssertTrue(overlay.isShowing)
        XCTAssertEqual(
            overlay.mode,
            .failure("Could not load the page.\nERR_NAME_NOT_RESOLVED", canRetry: true)
        )
        XCTAssertTrue(overlay.canRetry)
    }

    func testAFailureWithNothingToRetryShowsNoButton() {
        let overlay = model.overlay
        overlay.mode = .failure("There is no history to go back to.", canRetry: false)
        XCTAssertTrue(overlay.isShowing)
        XCTAssertFalse(overlay.canRetry)
    }

    func testPressingTryAgainReportsItOnce() {
        let overlay = model.overlay
        var retries = 0
        overlay.onRetry = { retries += 1 }
        overlay.mode = .failure("nope", canRetry: true)
        overlay.retry()
        XCTAssertEqual(retries, 1)
    }

    /// A failure with nowhere to go offers no button, so a press on one cannot
    /// re-issue anything.
    func testTryAgainDoesNothingWithoutSomethingToRetry() {
        let overlay = model.overlay
        var retries = 0
        overlay.onRetry = { retries += 1 }
        overlay.mode = .failure("nope", canRetry: false)
        overlay.retry()
        XCTAssertEqual(retries, 0)
    }

    func testClearingTheModeHidesIt() {
        let overlay = model.overlay
        overlay.mode = .failure("nope", canRetry: true)
        overlay.mode = nil
        XCTAssertFalse(overlay.isShowing)
        XCTAssertNil(overlay.mode)
        XCTAssertFalse(overlay.canRetry)
    }
}
