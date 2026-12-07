// AddressBar.swift — what the address bar's text means.
//
// Deciding "is this a URL, with which scheme, or a search?" is arithmetic, not
// UI, so it lives here and is exercised by the tests instead of being buried in
// an action method. Free of AppKit, so the test target compiles it on its own.

import Foundation

enum AddressBar {
    /// What the shell should do with what the user typed.
    enum Action: Equatable {
        /// Load this URL as it stands: it already carries its scheme.
        case navigate(String)
        /// Search for this text.
        case search(String)
    }

    /// The action for a typed string, or `nil` when there is nothing to do.
    ///
    /// - An explicit scheme wins, spaces and all: `https://example.com/a b` is a
    ///   URL the user pasted, not two words to search for.
    /// - Text with whitespace is a query.
    /// - A bare token is a host when it has a dot (`example.com`) or a port
    ///   (`localhost:8080`); otherwise it is a query, as in a browser.
    /// - Loopback keeps `http` — a development server on `:3000` is not serving
    ///   TLS — everything else is assumed to speak `https`.
    static func action(for input: String) -> Action? {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        if hasExplicitScheme(text) { return .navigate(text) }
        if text.contains(where: { $0.isWhitespace }) { return .search(text) }
        let host = host(of: text)
        if isLoopback(host) || isIPv4(host) { return .navigate("http://" + text) }
        guard looksLikeHostname(host) else { return .search(text) }
        return .navigate("https://" + text)
    }

    /// The search URL for a query.
    ///
    /// Encoding is restricted to unreserved characters, so an `&`, `+` or `=`
    /// the user typed inside a query cannot turn into URL syntax.
    static func searchURL(for query: String) -> String {
        let encoded = query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? query
        return "https://www.google.com/search?q=\(encoded)"
    }

    private static func hasExplicitScheme(_ text: String) -> Bool {
        let schemes = ["http://", "https://", "file://", "data:", "about:"]
        return schemes.contains { text.hasPrefix($0) }
    }

    /// The host part of `text`: no path, no port, and an IPv6 literal kept
    /// whole (`[::1]:8080` is `[::1]`).
    private static func host(of text: String) -> String {
        if text.hasPrefix("["), let close = text.firstIndex(of: "]") {
            return String(text[text.startIndex...close])
        }
        let withoutPath = text.split(separator: "/", maxSplits: 1).first.map(String.init) ?? text
        return withoutPath.split(separator: ":", maxSplits: 1).first.map(String.init) ?? text
    }

    private static func isLoopback(_ host: String) -> Bool {
        switch host.lowercased() {
        case "localhost", "::1", "[::1]": return true
        default: return host.hasPrefix("127.") || host.lowercased().hasPrefix("[::1]")
        }
    }

    /// Four decimal labels in 0...255 — the only dotted text that is an address.
    private static func isIPv4(_ host: String) -> Bool {
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count == 4 else { return false }
        return labels.allSatisfy { label in
            guard !label.isEmpty, label.count <= 3, label.allSatisfy(\.isNumber) else {
                return false
            }
            return Int(label).map { $0 <= 255 } ?? false
        }
    }

    /// A dotted name whose last label is a top-level domain.
    ///
    /// A decimal number is dotted too, so `contains(".")` would send `3.14` to
    /// the network; requiring a lettered last label keeps numbers as queries
    /// while `example.com`, `foo.co.uk` and `xn--bcher-kva.ch` stay hosts.
    private static func looksLikeHostname(_ host: String) -> Bool {
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count >= 2, labels.allSatisfy({ !$0.isEmpty }) else { return false }
        guard let tld = labels.last, tld.count >= 2 else { return false }
        return tld.allSatisfy { $0.isLetter || $0 == "-" }
    }
}
