// PageSurfaceView.swift — displays the engine's rendered RGBA pixel buffer and
// rasterizes text runs with CoreText.
//
// The engine is authoritative for layout: it produces the background pixels and
// a list of text runs (x, baseline, size, color, string). This view blits the
// background and draws the text with CoreText (the platform text service), so
// glyphs are real letters rather than placeholder blocks. No layout/parse logic
// lives here.

import AppKit
import CoreText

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
}

final class PageSurfaceView: NSView {
    private var image: CGImage?
    private var cs = CGColorSpaceCreateDeviceRGB()
    private var runs: [TextRun] = []
    private var engineSize = (w: 1, h: 1)
    var onKey: ((NSEvent) -> ())?
    /// Called with the scroll wheel event: pixel deltas for trackpads, line
    /// counts for classic wheels (see `hasPreciseScrollingDeltas`).
    var onScroll: ((NSEvent) -> ())?
    /// Shaped lines keyed by text/size/color, so scrolling does not rebuild a
    /// CTLine for every visible run on every frame.
    private var lineCache: [LineKey: CTLine] = [:]
    private struct LineKey: Hashable {
        let text: String
        let size: Int
        let family: String
        let weight: UInt16
        let italic: Bool
        let r: UInt8
        let g: UInt8
        let b: UInt8
    }
    /// Called when the pointer moves over the surface, in view coordinates.
    var onMouseMove: ((NSPoint) -> ())?
    private var trackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) { onKey?(event) }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    /// The engine turns this into `:hover` state and repaints only when the
    /// element under the pointer changes.
    override func mouseMoved(with event: NSEvent) {
        onMouseMove?(convert(event.locationInWindow, from: nil))
    }
    override func scrollWheel(with event: NSEvent) { onScroll?(event) }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.white.cgColor
    }

    required init?(coder: NSCoder) {
        return nil
    }

    /// Display an RGBA8 background buffer plus text runs (JSON from the engine).
    func present(pixels: [UInt8], width: UInt32, height: UInt32, textRunsJSON: String?) {
        guard width > 0, height > 0 else { return }
        let w = Int(width), h = Int(height)
        if engineSize.w != w || engineSize.h != h { lineCache.removeAll(keepingCapacity: true) }
        engineSize = (w, h)
        let bytesPerRow = w * 4
        guard pixels.count >= bytesPerRow * h else { return }

        let data = Data(pixels)
        data.withUnsafeBytes { raw in
            let provider = CGDataProvider(data: data as CFData)!
            let img = CGImage(
                width: w,
                height: h,
                bitsPerComponent: 8,
                bitsPerPixel: 32,
                bytesPerRow: bytesPerRow,
                space: cs,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: provider,
                decode: nil,
                shouldInterpolate: false,
                intent: .defaultIntent
            )
            self.image = img
        }
        self.runs = PageSurfaceView.parseRuns(textRunsJSON)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let image else { return }
        let ctx = NSGraphicsContext.current?.cgContext
        // Background: this view is not flipped, and a CGImage drawn into an
        // unflipped context already puts the buffer's first row at the top —
        // the same orientation the engine uses. Flipping the CTM here (as the
        // old code did) drew every background, image and SVG upside down while
        // CoreText text stayed upright.
        ctx?.draw(image, in: bounds)

        // Text: draw with CoreText in the view's (top-left) coordinate space.
        drawText(ctx)
    }

    private func drawText(_ ctx: CGContext?) {
        guard !runs.isEmpty else { return }
        let sx = bounds.width / CGFloat(engineSize.w)
        let sy = bounds.height / CGFloat(engineSize.h)
        let scale = max(sx, sy)
        if lineCache.count > 4096 { lineCache.removeAll(keepingCapacity: true) }
        for run in runs {
            let size = (CGFloat(run.size) * scale).rounded()
            let key = LineKey(text: run.text, size: Int(size), family: run.family,
                              weight: run.weight, italic: run.italic,
                              r: run.r, g: run.g, b: run.b)
            let line: CTLine
            if let cached = lineCache[key] {
                line = cached
            } else {
                let attr = TextRunAttrs.make(text: run.text,
                                             size: size,
                                             family: run.family,
                                             weight: run.weight,
                                             italic: run.italic,
                                             color: NSColor(red: CGFloat(run.r)/255.0,
                                                            green: CGFloat(run.g)/255.0,
                                                            blue: CGFloat(run.b)/255.0,
                                                            alpha: 1.0))
                line = CTLineCreateWithAttributedString(attr)
                lineCache[key] = line
            }
            let x = CGFloat(run.x) * sx
            let baseline = CGFloat(run.y) * sy
            ctx?.saveGState()
            // `overflow: hidden` clips the engine's text too. The context's y axis
            // runs upwards here, so the engine's top-left rect is flipped.
            if let clip = run.clip {
                let rect = CGRect(x: clip.minX * sx,
                                  y: bounds.height - clip.maxY * sy,
                                  width: clip.width * sx,
                                  height: clip.height * sy)
                if run.clipRadius > 0 {
                    // A corner radius larger than half the box makes the path
                    // invalid, which would silently drop the clip.
                    let r = min(CGFloat(run.clipRadius) * scale,
                                min(rect.width, rect.height) / 2)
                    let path = CGPath(roundedRect: rect, cornerWidth: r,
                                      cornerHeight: r, transform: nil)
                    ctx?.addPath(path)
                    ctx?.clip()
                } else {
                    ctx?.clip(to: rect)
                }
            }
            ctx?.textMatrix = .identity
            ctx?.translateBy(x: x, y: bounds.height - baseline)
            if let ctx { CTLineDraw(line, ctx) }
            ctx?.restoreGState()
        }
    }

    static func parseRuns(_ json: String?) -> [TextRun] {
        guard let json, let data = json.data(using: .utf8),
              let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            return []
        }
        return arr.compactMap { d in
            guard let x = (d["x"] as? NSNumber)?.floatValue,
                  let y = (d["y"] as? NSNumber)?.floatValue,
                  let size = (d["size"] as? NSNumber)?.floatValue,
                  let text = d["text"] as? String else { return nil }
            let clipValues = d["clip"] as? [NSNumber]
            return TextRun(x: x, y: y, size: size,
                           family: d["family"] as? String ?? "",
                           weight: UInt16(clamping: (d["weight"] as? NSNumber)?.intValue ?? 400),
                           italic: (d["italic"] as? NSNumber)?.boolValue ?? false,
                           r: UInt8((d["r"] as? NSNumber)?.intValue ?? 0),
                           g: UInt8((d["g"] as? NSNumber)?.intValue ?? 0),
                           b: UInt8((d["b"] as? NSNumber)?.intValue ?? 0),
                           text: text,
                           clip: clipValues.flatMap { c in
                               c.count >= 4
                                   ? CGRect(x: CGFloat(c[0].floatValue), y: CGFloat(c[1].floatValue),
                                            width: CGFloat(c[2].floatValue), height: CGFloat(c[3].floatValue))
                                   : nil
                           },
                           clipRadius: clipValues.flatMap { c in
                               c.count >= 5 ? c[4].floatValue : 0
                           } ?? 0)
        }
    }
}

private enum TextRunAttrs {
    /// The face a run is drawn with.
    ///
    /// This mirrors `font_for` in `swiftforge-text/src/coretext.rs` call for
    /// call — the same descriptor attributes for a named family, the same
    /// symbolic-trait copy of the system font — so the font layout measured is
    /// the font drawn here.
    static func font(size: CGFloat, family: String, weight: UInt16, italic: Bool) -> CTFont {
        let bold = weight >= 600
        var traits: CTFontSymbolicTraits = []
        if bold { traits.insert(.boldTrait) }
        if italic { traits.insert(.italicTrait) }

        if family.isEmpty {
            let base = CTFontCreateUIFontForLanguage(.system, size, nil)
                ?? CTFontCreateWithName("Helvetica" as CFString, size, nil)
            if traits.isEmpty { return base }
            if let styled = CTFontCreateCopyWithSymbolicTraits(base, size, nil, traits, traits) {
                return styled
            }
            return base
        }

        // `kCTFontTraitsAttribute` carries the weight (a float in -1..1) and the
        // symbolic bits, which together pick the family's nearest face.
        let attributes: [CFString: Any] = [
            kCTFontFamilyNameAttribute: family,
            kCTFontTraitsAttribute: [
                kCTFontWeightTrait: NSNumber(value: (Float(weight) - 400) / 750),
                kCTFontSymbolicTrait: NSNumber(value: traits.rawValue),
            ],
        ]
        let descriptor = CTFontDescriptorCreateWithAttributes(attributes as CFDictionary)
        return CTFontCreateWithFontDescriptor(descriptor, size, nil)
    }

    static func make(text: String, size: CGFloat, family: String, weight: UInt16,
                     italic: Bool, color: NSColor) -> NSAttributedString {
        let font = font(size: size, family: family, weight: weight, italic: italic)
        return NSAttributedString(
            string: text,
            attributes: [.font: font, .foregroundColor: color]
        )
    }
}