// DownloadsViewTests.swift — where a download goes and what its row says.
//
// These tests never launch NSApp and never touch the network: the naming rule
// takes its "does this file exist" answer as a closure, so the collisions are
// tested without a disk, and the row's words are tested without an engine.

import XCTest

@testable import SwiftForge

final class DownloadsViewTests: XCTestCase {
    func testTheFilenameComesFromTheAddress() {
        XCTAssertEqual(DownloadList.filename(for: "https://a.test/files/report.pdf"), "report.pdf")
        XCTAssertEqual(
            DownloadList.filename(for: "https://a.test/report.pdf?v=2#page"),
            "report.pdf",
            "a query and a fragment are not part of a file name"
        )
        XCTAssertEqual(
            DownloadList.filename(for: "https://a.test/"),
            "download",
            "an address that names no file gets a plain name"
        )
    }

    func testASecondFileOfOneNameDoesNotOverwriteTheFirst() {
        let directory = URL(fileURLWithPath: "/tmp/downloads", isDirectory: true)
        var taken: Set<String> = []

        let first = DownloadList.destination(
            directory: directory,
            filename: "report.pdf"
        ) { taken.contains($0.lastPathComponent) }
        taken.insert(first.lastPathComponent)

        let second = DownloadList.destination(
            directory: directory,
            filename: "report.pdf"
        ) { taken.contains($0.lastPathComponent) }
        taken.insert(second.lastPathComponent)

        let third = DownloadList.destination(
            directory: directory,
            filename: "report.pdf"
        ) { taken.contains($0.lastPathComponent) }

        XCTAssertEqual(first.lastPathComponent, "report.pdf")
        XCTAssertEqual(second.lastPathComponent, "report-1.pdf")
        XCTAssertEqual(third.lastPathComponent, "report-2.pdf")
        XCTAssertEqual(first.deletingLastPathComponent().path, "/tmp/downloads")
    }

    func testTheRowSaysWhatItKnowsAndNothingMore() {
        let started = DownloadList.item(
            url: "https://a.test/report.pdf",
            path: URL(fileURLWithPath: "/tmp/report.pdf")
        )
        XCTAssertTrue(started.isRunning)
        XCTAssertTrue(
            started.summary.contains("downloading"),
            "a running download says so: \(started.summary)"
        )
        XCTAssertFalse(
            started.summary.contains("%"),
            "the engine reports no total, so the row invents no percentage: \(started.summary)"
        )

        var done = started
        done.state = .finished(2_048)
        XCTAssertFalse(done.isRunning)
        XCTAssertTrue(done.summary.contains("2.0 KB"), "the size is spoken in units: \(done.summary)")
        XCTAssertTrue(done.summary.contains("/tmp/report.pdf"), "the reader is told where it went")

        var failed = started
        failed.state = .failed("the site answered with its sign-in page")
        XCTAssertTrue(
            failed.summary.hasPrefix("Failed:"),
            "a failure is a failure, not a saved file: \(failed.summary)"
        )
        XCTAssertTrue(failed.summary.contains("sign-in"))
    }

    func testAByterCountReadsInTheReadersUnits() {
        XCTAssertEqual(DownloadItem.size(0), "0 bytes")
        XCTAssertEqual(DownloadItem.size(512), "512 bytes")
        XCTAssertEqual(DownloadItem.size(1_536), "1.5 KB")
        XCTAssertEqual(DownloadItem.size(2_097_152), "2.0 MB")
    }
}
