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

final class PageSurfaceView: NSView {
    private var image: CGImage?
    private var cs = CGColorSpaceCreateDeviceRGB()
    /// The platform player's layers, one per video box (ADR 0066). They sit
    /// above the page's pixels, inside a layer that clips them to the view.
    private let media = MediaPlayerLayers()
    private var runs: [TextRun] = []
    private var engineSize = (w: 1, h: 1)
    var onKey: ((NSEvent) -> ())?
    /// Text the input context produced without a composition: a plain
    /// keystroke, a dead key's result, a composed character.
    var onInsertText: ((String) -> Void)?
    /// One IME update: `text` replaces the marked text written before, and
    /// `commit` ends the composition.
    var onComposition: ((String, Bool) -> Void)?
    /// The marked text an IME is composing, empty when none is.
    private var markedText = ""
    /// The caret's box in viewport CSS pixels (top-left origin), as the last
    /// frame reported it. The input method points its candidate window here.
    var imeCaretRect: CGRect?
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
        /// Tracking in hundredths of a point, so the key stays integral.
        let letterSpacing: Int
        let wordSpacing: Int
    }
    /// Called when the pointer moves over the surface, in view coordinates.
    var onMouseMove: ((NSPoint) -> ())?
    /// Called when the pointer leaves the surface: any hover preview is over.
    var onMouseExit: (() -> Void)?
    /// Called when the system appearance changes (light ↔ dark), so the page's
    /// `prefers-color-scheme` rules can follow it.
    var onAppearanceChange: (() -> Void)?
    private var trackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { true }

    /// A key the editing model owns (`Backspace`, arrows, `Tab`, `Enter`,
    /// `Escape`) goes straight to the engine, unless an IME is composing: then
    /// the input method needs it to edit or pick from its marked text.
    /// Everything else goes through the input context, which lets an IME build
    /// Japanese or Chinese text and hands the result back as `insertText`.
    override func keyDown(with event: NSEvent) {
        let shift = event.modifierFlags.contains(.shift)
        if !hasMarkedText(), ShellInput.namedKey(keyCode: event.keyCode, shift: shift) != nil {
            onKey?(event)
            return
        }
        if let context = inputContext {
            if !context.handleEvent(event) {
                onKey?(event)
            }
        } else {
            onKey?(event)
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        onAppearanceChange?()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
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
    override func mouseExited(with event: NSEvent) { onMouseExit?() }
    override func scrollWheel(with event: NSEvent) { onScroll?(event) }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.white.cgColor
        media.container.frame = bounds
        media.onCommand = { [weak self] node, command, value in
            self?.onMediaCommand?(node, command, value)
        }
        media.onDemands = { [weak self] done in
            guard let handler = self?.onMediaDemands else {
                done([])
                return
            }
            handler(done)
        }
        media.onPicture = { [weak self] node, width, height, rgba, done in
            guard let handler = self?.onMediaPicture else {
                done()
                return
            }
            handler(node, width, height, rgba, done)
        }
        layer?.addSublayer(media.container)
    }

    /// Put the platform player on each video box the engine reports, and follow
    /// its playhead (ADR 0066). The engine's rect is in viewport pixels, so the
    /// player scales it the way the frame is scaled.
    func presentMedia(_ elements: [MediaElement], title: String) {
        media.present(
            elements,
            in: bounds,
            engineSize: CGSize(width: engineSize.w, height: engineSize.h),
            title: title
        )
    }

    /// Called when the Mac's media keys, Control Center or the Now Playing
    /// panel ask for a transport change. The controller sends it to the engine,
    /// so the element's `paused` and `currentTime` follow (ADR 0066).
    var onMediaCommand: ((UInt32, String, Double) -> Void)?

    /// Called when the page reads an element's picture: a capture, a canvas
    /// read. The shell hands the player's frame to the engine (ADR 0077), and
    /// calls `done` when the engine took it.
    var onMediaPicture: ((UInt32, Int, Int, Data, @escaping () -> Void) -> Void)?
    /// Asks the engine which media elements read a picture (ADR 0077).
    var onMediaDemands: ((@escaping ([UInt32]) -> Void) -> Void)?

    required init?(coder: NSCoder) {
        return nil
    }

    /// Two frame buffers, alternating: the layer can still reference the image
    /// built from the last one while the next frame is written.
    private var frames: [Data] = []
    private var frameIndex = 0

    /// Display an RGBA8 frame, which `fill` writes straight into this view's
    /// buffer, plus text runs (JSON from the engine).
    ///
    /// Filling in place costs one copy of the frame instead of three: no 18 MB
    /// array to allocate and fill per frame at 2x, and no `Data` copy before the
    /// provider takes it.
    @discardableResult
    func present(
        width: UInt32,
        height: UInt32,
        textRunsJSON: String?,
        fill: (UnsafeMutableRawPointer, Int) -> Bool
    ) -> Bool {
        guard width > 0, height > 0 else { return false }
        let w = Int(width), h = Int(height)
        if engineSize.w != w || engineSize.h != h {
            lineCache.removeAll(keepingCapacity: true)
            frames.removeAll(keepingCapacity: true)
        }
        engineSize = (w, h)
        let bytesPerRow = w * 4
        let count = bytesPerRow * h
        if frames.isEmpty { frames = [Data(count: count), Data(count: count)] }
        frameIndex = (frameIndex + 1) % frames.count
        let filled = frames[frameIndex].withUnsafeMutableBytes { raw -> Bool in
            guard let base = raw.baseAddress else { return false }
            return fill(base, count)
        }
        guard filled else { return false }

        // `as CFData` shares the buffer and the provider retains it, so the next
        // frame goes to the other buffer rather than through a copy.
        guard let provider = CGDataProvider(data: frames[frameIndex] as CFData),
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
        else { return false }
        self.image = img
        self.runs = TextRun.parse(textRunsJSON)
        lastDirtyRects = [bounds]
        needsDisplay = true
        return true
    }

    /// The rects the last frame marked dirty, in this view's coordinates. A
    /// damaged frame invalidates only what it painted; the test reads this to
    /// check that.
    private(set) var lastDirtyRects: [NSRect] = []

    /// Whether the view already holds a frame of this size, so a damaged frame
    /// can be patched into it instead of copied whole.
    func canPatch(width: UInt32, height: UInt32) -> Bool {
        !frames.isEmpty && engineSize.w == Int(width) && engineSize.h == Int(height)
    }

    /// Patch the damaged rects of the frame the view already shows.
    ///
    /// `patch` runs **once**, inside the view's buffer, and must read the damage
    /// and copy it in one engine job: a read followed by a copy is two jobs, and
    /// the rects then describe a frame the copy no longer reads. It answers what
    /// it patched and how far the frame scrolled.
    ///
    /// Only those rects are copied: a caret or a keystroke costs a band, not the
    /// whole surface. The displayed buffer is mutated on the main thread only,
    /// and the image is rebuilt over it before anything can draw — the invariant
    /// that makes in-place patching safe (ADR 0055, D5).
    ///
    /// Returns false when the view has no frame of this size, when nothing
    /// changed, or when the whole frame moved, so the caller falls back to a
    /// full blit.
    @discardableResult
    func presentDamage(
        width: UInt32,
        height: UInt32,
        textRunsJSON: String?,
        patch: (UnsafeMutableRawPointer, Int) -> (rects: [DamageRect], shift: Int32)
    ) -> Bool {
        guard canPatch(width: width, height: height) else { return false }
        let bytesPerRow = Int(width) * 4
        var patched: [DamageRect] = []
        var shift: Int32 = 0
        frames[frameIndex].withUnsafeMutableBytes { raw in
            guard let base = raw.baseAddress else { return }
            (patched, shift) = patch(base, bytesPerRow)
        }
        guard shift == 0, !patched.isEmpty, let image = rebuildImage() else { return false }
        self.image = image
        self.runs = TextRun.parse(textRunsJSON)
        // Only what changed is invalidated. AppKit clips `draw` to this, and
        // `drawText` skips the runs outside it, so the CoreText walk no longer
        // grows with the document.
        let scale = bounds.width / CGFloat(engineSize.w)
        lastDirtyRects = patched.map { $0.inView(scale: scale, viewHeight: bounds.height) }
        for rect in lastDirtyRects {
            setNeedsDisplay(rect)
        }
        return true
    }

    /// Apply a frame the engine produced on another thread. Main thread only.
    ///
    /// A whole frame swaps buffers the way `present` does. A damaged frame
    /// patches the buffer on screen: one memcpy per rect, so no engine work and
    /// no full-frame copy happens here (ADR 0059).
    ///
    /// Answers false when the view cannot patch this frame — no buffer of that
    /// size yet — so the caller copies it whole.
    @discardableResult
    func apply(_ frame: EngineFrame) -> Bool {
        let w = Int(frame.width), h = Int(frame.height)
        guard w > 0, h > 0 else { return false }
        let resized = engineSize.w != w || engineSize.h != h
        if resized {
            lineCache.removeAll(keepingCapacity: true)
            frames.removeAll(keepingCapacity: true)
        }
        engineSize = (w, h)
        let bytesPerRow = w * 4
        let count = bytesPerRow * h
        if let whole = frame.whole {
            guard whole.count == count else { return false }
            if frames.count != 2 { frames = [Data(count: count), Data(count: count)] }
            frameIndex = (frameIndex + 1) % frames.count
            frames[frameIndex] = whole
            guard let image = rebuildImage() else { return false }
            self.image = image
            self.runs = TextRun.parse(frame.textRunsJSON)
            lastDirtyRects = [bounds]
            needsDisplay = true
            return true
        }
        // Nothing changed: there is no pixel to patch.
        guard !frame.pieces.isEmpty else { return true }
        guard !resized, frame.shift == 0,
              frames.indices.contains(frameIndex),
              frames[frameIndex].count == count
        else { return false }
        var patched: [DamageRect] = []
        frames[frameIndex].withUnsafeMutableBytes { raw in
            guard let base = raw.baseAddress else { return }
            for piece in frame.pieces {
                let rect = piece.rect
                let origin = Int(rect.y) * bytesPerRow + Int(rect.x) * 4
                frame.pixels.withUnsafeBytes { source in
                    guard let src = source.baseAddress else { return }
                    for row in 0..<Int(rect.height) {
                        let destination = base.advanced(by: origin + row * bytesPerRow)
                        let line = src.advanced(by: piece.offset + row * piece.bytesPerRow)
                        destination.copyMemory(from: line, byteCount: piece.bytesPerRow)
                    }
                }
                patched.append(rect)
            }
        }
        guard !patched.isEmpty, let image = rebuildImage() else { return false }
        self.image = image
        self.runs = TextRun.parse(frame.textRunsJSON)
        let scale = bounds.width / CGFloat(engineSize.w)
        lastDirtyRects = patched.map { $0.inView(scale: scale, viewHeight: bounds.height) }
        for rect in lastDirtyRects {
            setNeedsDisplay(rect)
        }
        return true
    }

    /// Build a `CGImage` over the current frame buffer without copying it.
    private func rebuildImage() -> CGImage? {
        let w = engineSize.w, h = engineSize.h
        guard w > 0, h > 0,
              let provider = CGDataProvider(data: frames[frameIndex] as CFData)
        else { return nil }
        return CGImage(
            width: w,
            height: h,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: w * 4,
            space: cs,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider,
            decode: nil,
            shouldInterpolate: false,
            intent: .defaultIntent
        )
    }

#if DEBUG
    /// Called after every draw with what each pass cost (seconds) and how many
    /// text runs the CoreText pass drew — the numbers a frame-cost question
    /// needs, without attaching a profiler. Debug builds only.
    var onFrameDrawn: ((_ imageSeconds: Double, _ textSeconds: Double, _ runs: Int) -> Void)?
    /// When false, `draw` skips the CoreText pass, so a measurement can tell the
    /// background blit and the text apart.
    var textEnabled = true
#endif

    // MARK: - Accessibility

    /// Expose `root` to VoiceOver: the view is the document (`AXWebArea`) and
    /// every node the engine exposed becomes an `NSAccessibilityElement` child,
    /// in tree order, so a role, a name and a frame survive the trip.
    ///
    /// A node whose `exactFrame` is false has no box of its own and reports its
    /// ancestor's frame; it is still exposed, with that ancestor's frame, as a
    /// browser's tree does. A nil tree leaves the view with no children rather
    /// than with a tree from the previous document.
    ///
    /// The engine's rectangles are CSS pixels in document space with y growing
    /// downwards, scrolled by `scrollY`. This view is unflipped and shows the
    /// scrolled document, so each rectangle is flipped and the offset
    /// subtracted; in a window it is then converted to screen coordinates, which
    /// is what `NSAccessibility` takes.
    func presentAccessibility(_ root: AccessibilityNode?, scrollY: CGFloat) {
        guard let root else {
            setAccessibilityChildren(nil)
            return
        }
        setAccessibilityRole(NSAccessibility.Role(rawValue: "AXWebArea"))
        setAccessibilityLabel(root.name.isEmpty ? "Page" : root.name)
        setAccessibilityChildren(root.children.map { makeElement(from: $0, scrollY: scrollY) })
    }

    private func makeElement(from node: AccessibilityNode, scrollY: CGFloat) -> NSAccessibilityElement {
        let rect = parentRect(of: node, scrollY: scrollY)
        let element = NSAccessibilityElement()
        element.setAccessibilityRole(NSAccessibility.Role(rawValue: node.roleTag))
        element.setAccessibilityLabel(node.name.isEmpty ? "" : node.name)
        element.setAccessibilityValue(node.value)
        element.setAccessibilityParent(self)
        // The parent is this view, so the box is its space; AppKit converts it
        // to the screen where VoiceOver needs that.
        element.setAccessibilityFrameInParentSpace(rect)
        element.setAccessibilityChildren(
            node.children.map { makeElement(from: $0, scrollY: scrollY) }
        )
        return element
    }

    /// A node's box in this view's coordinates: the engine's document-space
    /// rectangle, flipped (this view is unflipped) and moved by the page's
    /// scroll offset. The arithmetic lives in `AccessibilityGeometry` so a test
    /// can pin it without a window.
    private func parentRect(of node: AccessibilityNode, scrollY: CGFloat) -> NSRect {
        AccessibilityGeometry.parentRect(
            of: node.frame,
            scrollY: scrollY,
            viewHeight: bounds.height
        )
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let image else { return }
        let ctx = NSGraphicsContext.current?.cgContext
        // Background: this view is not flipped, and a CGImage drawn into an
        // unflipped context already puts the buffer's first row at the top —
        // the same orientation the engine uses. Flipping the CTM here (as the
        // old code did) drew every background, image and SVG upside down while
        // CoreText text stayed upright.
#if DEBUG
        let started = CFAbsoluteTimeGetCurrent()
#endif
        ctx?.draw(image, in: bounds)
#if DEBUG
        let blitted = CFAbsoluteTimeGetCurrent()
        // Text: draw with CoreText in the view's (top-left) coordinate space.
        let drawn = textEnabled ? drawText(ctx, in: dirtyRect) : 0
        onFrameDrawn?(blitted - started, CFAbsoluteTimeGetCurrent() - blitted, drawn)
#else
        // Text: draw with CoreText in the view's (top-left) coordinate space.
        drawText(ctx, in: dirtyRect)
#endif
    }

#if DEBUG
    /// The view exactly as it is on screen (background and text): what the
    /// scroll-frame test compares a damaged frame against.
    func captureBitmap() -> NSBitmapImageRep? {
        guard bounds.width > 0, bounds.height > 0,
              let rep = bitmapImageRepForCachingDisplay(in: bounds)
        else { return nil }
        cacheDisplay(in: bounds, to: rep)
        return rep
    }
#endif

    @discardableResult
    private func drawText(_ ctx: CGContext?, in dirty: NSRect) -> Int {
        guard !runs.isEmpty else { return 0 }
        var drawn = 0
        let sx = bounds.width / CGFloat(engineSize.w)
        let sy = bounds.height / CGFloat(engineSize.h)
        let scale = max(sx, sy)
        if lineCache.count > 4096 { lineCache.removeAll(keepingCapacity: true) }
        for run in runs {
            let size = (CGFloat(run.size) * scale).rounded()
            let letterSpacing = CGFloat(run.letterSpacing) * scale
            let wordSpacing = CGFloat(run.wordSpacing) * scale
            let key = LineKey(text: run.text, size: Int(size), family: run.family,
                              weight: run.weight, italic: run.italic,
                              r: run.r, g: run.g, b: run.b,
                              letterSpacing: Int(letterSpacing * 100),
                              wordSpacing: Int(wordSpacing * 100))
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
                                                            alpha: 1.0),
                                             letterSpacing: letterSpacing,
                                             wordSpacing: wordSpacing)
                line = CTLineCreateWithAttributedString(attr)
                lineCache[key] = line
            }
            let x = CGFloat(run.x) * sx
            let baseline = CGFloat(run.y) * sy
            // A damaged frame redraws only the rects it invalidated: a run whose
            // box lies outside that rect was painted by an earlier pass and is
            // still on screen. Without this the text walk costs the whole page
            // for a one-line change (ADR 0055, D5).
            let margin: CGFloat = run.rotation == nil ? 0 : size
            if runIsOutside(line, x: x, baseline: baseline, margin: margin, dirty: dirty) {
                continue
            }
            ctx?.saveGState()
            // `transform: rotate()` turns the run with its box. The pivot is in
            // engine space (y down); this context's y runs upwards, so the pivot
            // is flipped and a clockwise engine angle turns the other way.
            if let rot = run.rotation {
                let pivotX = CGFloat(rot.cx) * sx
                let pivotY = bounds.height - CGFloat(rot.cy) * sy
                ctx?.translateBy(x: pivotX, y: pivotY)
                ctx?.rotate(by: -CGFloat(rot.angle))
                ctx?.translateBy(x: -pivotX, y: -pivotY)
            }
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
            drawn += 1
        }
        return drawn
    }

    /// Whether a shaped run falls entirely outside the region being redrawn.
    ///
    /// The box is the line's typographic bounds around its baseline, grown by
    /// `margin` on every side — a rotated run needs the whole line's height, so
    /// its turned glyphs are never skipped.
    private func runIsOutside(
        _ line: CTLine, x: CGFloat, baseline: CGFloat, margin: CGFloat, dirty: NSRect
    ) -> Bool {
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        var leading: CGFloat = 0
        let width = CGFloat(CTLineGetTypographicBounds(line, &ascent, &descent, &leading))
        let top = bounds.height - baseline
        let box = NSRect(
            x: x - margin,
            y: top - descent - margin,
            width: width + margin * 2,
            height: ascent + descent + margin * 2
        )
        return !box.intersects(dirty)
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
                     italic: Bool, color: NSColor,
                     letterSpacing: CGFloat = 0, wordSpacing: CGFloat = 0) -> NSAttributedString {
        let font = font(size: size, family: family, weight: weight, italic: italic)
        let attr = NSMutableAttributedString(
            string: text,
            attributes: [.font: font, .foregroundColor: color]
        )
        // `kern` advances the pen after a glyph, which is exactly what
        // `letter-spacing` asks for; a word gap carries `word-spacing` too. The
        // layout measured the line with both, so drawing without them overlaps
        // glyphs the engine left room for.
        guard letterSpacing != 0 || wordSpacing != 0 else { return attr }
        var offset = 0
        for ch in text {
            let length = String(ch).utf16.count
            let advance = letterSpacing + (ch.isWhitespace ? wordSpacing : 0)
            if advance != 0 {
                attr.addAttribute(.kern, value: advance,
                                  range: NSRange(location: offset, length: length))
            }
            offset += length
        }
        return attr
    }
}
// MARK: - Input method (IME)

// An isolated conformance: the input context calls these on the main thread,
// and the view is main-actor isolated (Swift 6.2, `ConformanceIsolation`).
extension PageSurfaceView: @MainActor NSTextInputClient {
    /// The text of what the input method handed over. An input method sends a
    /// plain `String` or an attributed one, and the marked candidate arrives as
    /// the second kind: reading only `String` turns every keystroke into an
    /// empty update, so nothing appears in the page.
    private static func plainText(_ string: Any) -> String {
        if let text = string as? String { return text }
        if let attributed = string as? NSAttributedString { return attributed.string }
        return ""
    }

    /// Text the input method produced. While it was composing, this is the
    /// commit of the marked text and arrives once; otherwise it is plain typed
    /// input.
    func insertText(_ string: Any, replacementRange: NSRange) {
        let text = Self.plainText(string)
        guard !text.isEmpty else { return }
        if hasMarkedText() {
            markedText = ""
            onComposition?(text, true)
        } else {
            onInsertText?(text)
        }
    }

    /// Marked (uncommitted) text: the candidate the input method is building.
    /// Each update replaces the previous one, and an empty string cancels the
    /// composition.
    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        let text = Self.plainText(string)
        markedText = text
        onComposition?(text, text.isEmpty)
    }

    /// The input method asked for the marked text to become real text.
    func unmarkText() {
        let text = markedText
        markedText = ""
        onComposition?(text, true)
    }

    func hasMarkedText() -> Bool { !markedText.isEmpty }

    func markedRange() -> NSRange {
        guard hasMarkedText() else { return NSRange(location: NSNotFound, length: 0) }
        return NSRange(location: 0, length: markedText.utf16.count)
    }

    func selectedRange() -> NSRange {
        guard hasMarkedText() else { return NSRange(location: NSNotFound, length: 0) }
        return NSRange(location: markedText.utf16.count, length: 0)
    }

    func attributedSubstring(
        forProposedRange range: NSRange, actualRange: NSRangePointer?
    ) -> NSAttributedString? {
        nil
    }

    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }

    /// Where the candidate list points: the caret's box from the last frame.
    /// Without a caret (nothing editable is focused) it opens at the middle of
    /// the surface, rather than at a point the page never named.
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        // The engine's y counts down from the top; this view is unflipped.
        let rect = imeCaretRect.map {
            NSRect(
                x: $0.minX,
                y: bounds.height - $0.maxY,
                width: max(1, $0.width),
                height: max(1, $0.height)
            )
        } ?? NSRect(x: bounds.midX, y: bounds.midY, width: 1, height: 1)
        guard let window else { return rect }
        return window.convertToScreen(convert(rect, to: nil))
    }

    func characterIndex(for point: NSPoint) -> Int { 0 }
}
