// AddressBarTests.swift — what the address bar's text becomes.
//
// The rules the shell applies before it loads anything: which text is a URL,
// which gets a scheme, which is a query, and how a query is escaped.

import XCTest

@testable import SwiftForge

final class AddressBarTests: XCTestCase {
    func testAnEmptyBarDoesNothing() {
        XCTAssertNil(AddressBar.action(for: ""))
        XCTAssertNil(AddressBar.action(for: "   \n\t"))
    }

    func testAnExplicitSchemeIsKeptAsTyped() {
        for url in [
            "https://example.com/a?b=1#c",
            "http://localhost:8080/",
            "file:///tmp/page.html",
            "data:text/html,<p>hi</p>",
            "about:blank",
        ] {
            XCTAssertEqual(AddressBar.action(for: url), .navigate(url), url)
        }
    }

    func testASchemeBeatsSpaces() {
        // A pasted URL with a space in its path is still a URL.
        XCTAssertEqual(
            AddressBar.action(for: "  https://example.com/a b  "),
            .navigate("https://example.com/a b")
        )
    }

    func testSpacesMeanASearch() {
        XCTAssertEqual(AddressBar.action(for: "swift forge"), .search("swift forge"))
        XCTAssertEqual(AddressBar.action(for: "  swift forge  "), .search("swift forge"))
    }

    func testABareHostGetsHttps() {
        XCTAssertEqual(AddressBar.action(for: "example.com"), .navigate("https://example.com"))
        XCTAssertEqual(
            AddressBar.action(for: "example.com/docs?q=1"),
            .navigate("https://example.com/docs?q=1")
        )
        XCTAssertEqual(
            AddressBar.action(for: "example.com:8443/x"),
            .navigate("https://example.com:8443/x")
        )
    }

    func testLoopbackKeepsHttp() {
        // A local server is not serving TLS; assuming https:// there only fails.
        XCTAssertEqual(
            AddressBar.action(for: "localhost:8080"),
            .navigate("http://localhost:8080")
        )
        XCTAssertEqual(
            AddressBar.action(for: "127.0.0.1:3000/x"),
            .navigate("http://127.0.0.1:3000/x")
        )
        XCTAssertEqual(AddressBar.action(for: "[::1]:9000"), .navigate("http://[::1]:9000"))
        XCTAssertEqual(AddressBar.action(for: "LocalHost:3000"), .navigate("http://LocalHost:3000"))
    }

    func testASingleWordIsAQuery() {
        XCTAssertEqual(AddressBar.action(for: "intranet"), .search("intranet"))
        XCTAssertEqual(AddressBar.action(for: "localhost"), .navigate("http://localhost"))
    }

    func testADecimalNumberIsAQueryNotAnAddress() {
        // `3.14` is dotted but its last label is not a top-level domain; sending
        // it to the network asked for a host called "14".
        XCTAssertEqual(AddressBar.action(for: "3.14"), .search("3.14"))
        XCTAssertEqual(AddressBar.action(for: "1.2.3"), .search("1.2.3"))
        XCTAssertEqual(AddressBar.action(for: "2.0"), .search("2.0"))
    }

    func testAnAddressIsStillAnAddress() {
        // The dotted-number rule must not turn real addresses into searches.
        XCTAssertEqual(
            AddressBar.action(for: "127.0.0.1:8080/x"),
            .navigate("http://127.0.0.1:8080/x")
        )
        XCTAssertEqual(
            AddressBar.action(for: "192.168.1.10"),
            .navigate("http://192.168.1.10")
        )
        XCTAssertEqual(AddressBar.action(for: "foo.co.uk"), .navigate("https://foo.co.uk"))
        XCTAssertEqual(AddressBar.action(for: "note.md"), .navigate("https://note.md"))
    }

    func testTheQueryIsEscaped() {
        // `&` and `+` inside a query must not turn into URL syntax.
        let url = AddressBar.searchURL(for: "a&b c+d")
        XCTAssertEqual(url, "https://www.google.com/search?q=a%26b%20c%2Bd")
    }
}
