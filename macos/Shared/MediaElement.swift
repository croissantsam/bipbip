// MediaElement.swift — the engine's media snapshot, as the shell reads it.
//
// The engine owns the element, its playhead and its events; the shell plays the
// picture with the platform player (ADR 0066). This file is the shell's side of
// that contract: the JSON `sf_page_media_json` writes becomes one value per
// element, with the URL already resolved and the box already laid out. A
// snapshot that does not parse answers no elements, never a made-up one.
//
// Kept free of AppKit so the unit-test target compiles it on its own; the player
// itself lives in the shell.

import CoreGraphics
import Foundation

/// One media element of the document, at the moment the frame was painted.
struct MediaElement: Equatable {
    /// The document node, which is what a transport command names.
    let node: UInt32
    /// `video` or `audio`.
    let tag: String
    /// The `src`, resolved against the document URL by the engine.
    let url: String
    /// The element's box, in engine coordinates: CSS pixels, viewport space,
    /// y growing downwards. Empty for an `<audio>`.
    let rect: CGRect
    /// `fill`, `contain`, `cover`, `none` or `scale-down`: how the picture fits
    /// the box, as the cascade set it.
    let objectFit: String
    let paused: Bool
    /// Whether the page made the element silent: `<video muted>` is the page's
    /// decision about sound, and the shell's player must follow it.
    let muted: Bool
    /// The element's gain, 0 to 1.
    let volume: Double
    /// The playhead, in seconds.
    let time: Double
    /// The source's length, in seconds.
    let duration: Double
    /// The picture size the container names, not the box's.
    let naturalWidth: Int
    let naturalHeight: Int
    /// Whether the engine has a source it read: only then is there anything for
    /// the platform player to open.
    let ready: Bool
    /// Whether the page asked for picture-in-picture and no one left it yet.
    /// The shell shows its floating window on this element (ADR 0068).
    let pictureInPicture: Bool
    /// Whether the page asked for the element's picture, through a capture or a
    /// canvas read. A confined renderer decodes nothing, so the shell lends the
    /// picture its player paints (ADR 0077).
    let needsPicture: Bool

    /// The URL the platform player can open, or nil when it cannot.
    ///
    /// A `data:` URL is the engine's own business: `AVPlayer` opens no such
    /// thing, so the shell leaves it to the engine's paint path.
    var playableURL: URL? {
        guard let url = URL(string: url),
              let scheme = url.scheme?.lowercased(),
              ["http", "https", "file"].contains(scheme)
        else { return nil }
        return url
    }

    /// Parse the engine's snapshot. Absent, broken or element-less JSON answers
    /// an empty list: "the page has no media" and "the snapshot failed" are both
    /// nothing to paint.
    static func parse(_ json: String?) -> [MediaElement] {
        guard let json, let data = json.data(using: .utf8),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = root["elements"] as? [[String: Any]]
        else {
            return []
        }
        return list.compactMap { dict in
            guard let node = (dict["node"] as? NSNumber)?.uint32Value else { return nil }
            let box = dict["rect"] as? [String: Any] ?? [:]
            return MediaElement(
                node: node,
                tag: dict["tag"] as? String ?? "",
                url: dict["url"] as? String ?? "",
                rect: CGRect(
                    x: number(box["x"]),
                    y: number(box["y"]),
                    width: number(box["width"]),
                    height: number(box["height"])
                ),
                objectFit: dict["objectFit"] as? String ?? "fill",
                paused: (dict["paused"] as? NSNumber)?.boolValue ?? true,
                muted: (dict["muted"] as? NSNumber)?.boolValue ?? false,
                volume: number(dict["volume"]),
                time: number(dict["time"]),
                duration: number(dict["duration"]),
                naturalWidth: Int(number(dict["width"])),
                naturalHeight: Int(number(dict["height"])),
                ready: (dict["ready"] as? NSNumber)?.boolValue ?? false,
                pictureInPicture: (dict["pictureInPicture"] as? NSNumber)?.boolValue ?? false,
                needsPicture: (dict["needsPicture"] as? NSNumber)?.boolValue ?? false
            )
        }
    }

    private static func number(_ value: Any?) -> Double {
        (value as? NSNumber)?.doubleValue ?? 0
    }
}
