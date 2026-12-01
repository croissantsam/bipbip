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
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) { onKey?(event) }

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
        ctx?.saveGState()
        // Background: flip to match the engine's top-left buffer.
        ctx?.translateBy(x: 0, y: bounds.height)
        ctx?.scaleBy(x: 1, y: -1)
        ctx?.draw(image, in: bounds)
        ctx?.restoreGState()

        // Text: draw with CoreText in the view's (top-left) coordinate space.
        drawText(ctx)
    }

    private func drawText(_ ctx: CGContext?) {
        guard !runs.isEmpty else { return }
        let sx = bounds.width / CGFloat(engineSize.w)
        let sy = bounds.height / CGFloat(engineSize.h)
        let scale = max(sx, sy)
        for run in runs {
            let attr = TextRunAttrs.make(text: run.text,
                                         size: CGFloat(run.size) * scale,
                                         color: NSColor(red: CGFloat(run.r)/255.0,
                                                        green: CGFloat(run.g)/255.0,
                                                        blue: CGFloat(run.b)/255.0,
                                                        alpha: 1.0))
            let line = CTLineCreateWithAttributedString(attr)
            let x = CGFloat(run.x) * sx
            let baseline = CGFloat(run.y) * sy
            ctx?.saveGState()
            ctx?.textMatrix = .identity
            ctx?.translateBy(x: x, y: bounds.height - baseline)
            CTLineDraw(line, ctx!)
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