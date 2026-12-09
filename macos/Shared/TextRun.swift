// TextRun.swift — one text run of the engine's frame, as the shell draws it.
//
// Kept free of AppKit so the unit-test target can compile it on its own: this
// file is the contract between the engine's JSON and CoreText.

import CoreGraphics
import Foundation

struct TextRun {
    let x: Float
    let y: Float
    let size: Float
    /// Family already resolved by the engine's cascade ("" = system UI font).
    let family: String
    /// CSS font-weight (400 is normal).
    let weight: UInt16
    let italic: Bool
    let r: UInt8
    let g: UInt8
    let b: UInt8
    let text: String
    /// The engine-space area the run must stay inside (`overflow: hidden`),
    /// top-left origin; nil = unclipped.
    let clip: CGRect?
    /// Corner radius of the clip in engine px (0 = square).
    let clipRadius: Float
    /// CSS `letter-spacing` in engine px, added after every glyph.
    let letterSpacing: Float
    /// CSS `word-spacing` in engine px, added at every word gap.
    let wordSpacing: Float
    /// `transform: rotate()` on the run or an ancestor: the angle in radians
    /// (clockwise, as engine space measures it) and the pivot in engine px.
    /// nil = upright.
    let rotation: (angle: Float, cx: Float, cy: Float)?

    /// Parse the engine's JSON array of runs. A malformed document yields no
    /// runs rather than a crash: the frame's background still paints.
    static func parse(_ json: String?) -> [TextRun] {
        guard let json, let data = json.data(using: .utf8),
              let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]]
        else {
            return []
        }
        return arr.compactMap { d -> TextRun? in
            guard let x = (d["x"] as? NSNumber)?.floatValue,
                  let y = (d["y"] as? NSNumber)?.floatValue,
                  let size = (d["size"] as? NSNumber)?.floatValue,
                  let text = d["text"] as? String
            else { return nil }
            let clipValues = d["clip"] as? [NSNumber]
            return TextRun(
                x: x,
                y: y,
                size: size,
                family: d["family"] as? String ?? "",
                weight: UInt16(clamping: (d["weight"] as? NSNumber)?.intValue ?? 400),
                italic: (d["italic"] as? NSNumber)?.boolValue ?? false,
                r: UInt8(clamping: (d["r"] as? NSNumber)?.intValue ?? 0),
                g: UInt8(clamping: (d["g"] as? NSNumber)?.intValue ?? 0),
                b: UInt8(clamping: (d["b"] as? NSNumber)?.intValue ?? 0),
                text: text,
                clip: clipValues.flatMap { c in
                    c.count >= 4
                        ? CGRect(x: CGFloat(c[0].floatValue), y: CGFloat(c[1].floatValue),
                                 width: CGFloat(c[2].floatValue), height: CGFloat(c[3].floatValue))
                        : nil
                },
                clipRadius: clipValues.flatMap { c in
                    c.count >= 5 ? c[4].floatValue : 0
                } ?? 0,
                letterSpacing: (d["ls"] as? NSNumber)?.floatValue ?? 0,
                wordSpacing: (d["ws"] as? NSNumber)?.floatValue ?? 0,
                rotation: (d["rot"] as? [NSNumber]).flatMap { r in
                    r.count >= 3
                        ? (angle: r[0].floatValue, cx: r[1].floatValue, cy: r[2].floatValue)
                        : nil
                }
            )
        }
    }
}
