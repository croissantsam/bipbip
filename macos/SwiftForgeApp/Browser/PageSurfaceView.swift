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
    let r: UInt8
    let g: UInt8
    let b: UInt8
    let text: String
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
        let r: UInt8
        let g: UInt8
        let b: UInt8
    }
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) { onKey?(event) }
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
            let key = LineKey(text: run.text, size: Int(size), r: run.r, g: run.g, b: run.b)
            let line: CTLine
            if let cached = lineCache[key] {
                line = cached
            } else {
                let attr = TextRunAttrs.make(text: run.text,
                                             size: size,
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
            return TextRun(x: x, y: y, size: size,
                           r: UInt8((d["r"] as? NSNumber)?.intValue ?? 0),
                           g: UInt8((d["g"] as? NSNumber)?.intValue ?? 0),
                           b: UInt8((d["b"] as? NSNumber)?.intValue ?? 0),
                           text: text)
        }
    }
}

private enum TextRunAttrs {
    static func make(text: String, size: CGFloat, color: NSColor) -> NSAttributedString {
        let font = CTFontCreateUIFontForLanguage(.system, size, nil) ?? CTFontCreateWithName("Helvetica" as CFString, size, nil)
        return NSAttributedString(
            string: text,
            attributes: [.font: font, .foregroundColor: color]
        )
    }
}