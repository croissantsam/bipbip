// DownloadTests.swift — the shell's download call, through a real socket.
//
// Why a loopback server rather than a mock: the point of this call is that the
// engine streams a body to disk and reports progress as it lands, and a mock
// would prove neither. A single-connection server on 127.0.0.1 stands in for the
// site; the file it writes is compared byte for byte.

import Darwin
import XCTest

@MainActor
final class DownloadTests: XCTestCase {
    func testTheBodyIsSavedToTheFileAndProgressIsReported() throws {
        let body = String(repeating: "swiftforge\n", count: 4_000)
        let (url, served) = try serveOnce(body)
        defer { served.wait() }

        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let page = engine.makePage()
        let directory = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-download-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let destination = directory.appendingPathComponent("payload.txt")

        var ticks: [UInt64] = []
        let result = page.download(url: url, to: destination.path) { ticks.append($0) }

        switch result {
        case .failure(let failure):
            XCTFail("the download failed: \(failure.message)")
        case .success(let bytes):
            XCTAssertEqual(bytes, UInt64(body.utf8.count), "the bytes written are the bytes served")
            XCTAssertEqual(
                try String(contentsOf: destination, encoding: .utf8),
                body,
                "the file on disk is the body"
            )
            XCTAssertGreaterThanOrEqual(ticks.count, 2, "progress arrives while the bytes land: \(ticks)")
            XCTAssertEqual(ticks.last, bytes, "the last report is the total")
        }
    }

    func testAnAddressTheEngineCannotFetchIsAFailureNotAFile() {
        let engine = Engine(userAgent: "SwiftForge/test (Macintosh)", diagnostics: false)
        let page = engine.makePage()
        let destination = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("sf-download-never-\(UUID().uuidString)")
        let result = page.download(url: "ftp://127.0.0.1/nothing", to: destination.path)
        switch result {
        case .success:
            XCTFail("an unsupported scheme is not a download")
        case .failure(let failure):
            XCTAssertFalse(failure.message.isEmpty, "a failure names its reason")
        }
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: destination.path),
            "a failed download leaves no file"
        )
    }

    /// Serve `body` once over loopback HTTP; the semaphore signals when the
    /// connection is closed and the listening socket is gone.
    private func serveOnce(_ body: String) throws -> (String, DispatchSemaphore) {
        let listener = socket(AF_INET, SOCK_STREAM, 0)
        XCTAssertGreaterThanOrEqual(listener, 0, "a listening socket")
        var yes: Int32 = 1
        setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))

        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = 0
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        // `Darwin.bind`, not `bind`: the latter is an NSObject binding method on
        // this XCTestCase.
        let bound = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { raw in
                Darwin.bind(listener, raw, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        XCTAssertEqual(bound, 0, "bind loopback")
        XCTAssertEqual(listen(listener, 1), 0, "listen")

        var chosen = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &chosen) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { raw in
                getsockname(listener, raw, &length)
            }
        }
        let port = UInt16(bigEndian: chosen.sin_port)

        let payload = Array(body.utf8)
        let done = DispatchSemaphore(value: 0)
        Thread.detachNewThread {
            let client = accept(listener, nil, nil)
            if client >= 0 {
                var request = [UInt8](repeating: 0, count: 2048)
                _ = read(client, &request, request.count)
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\n"
                    + "content-length: \(payload.count)\r\nconnection: close\r\n\r\n"
                head.utf8.withContiguousStorageIfAvailable { bytes in
                    _ = write(client, bytes.baseAddress, bytes.count)
                }
                payload.withUnsafeBytes { raw in
                    _ = write(client, raw.baseAddress, payload.count)
                }
                close(client)
            }
            close(listener)
            done.signal()
        }
        return ("http://127.0.0.1:\(port)/payload.txt", done)
    }
}
