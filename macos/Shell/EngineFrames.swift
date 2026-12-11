// EngineFrames.swift — a frame the engine produced off the main thread.
//
// A frame is not a copy of a picture: it runs the page. Speedometer's "Start
// Test" advances one test step per animation frame, and on this engine a step is
// seconds of script. The shell used to ask for that frame with a synchronous
// call, so the main thread waited for it and the window froze (ADR 0059).
//
// `Page.frameAsync` paints, reads the damage and copies the pixels in ONE engine
// job, then hands the result to the main queue. The main thread only patches its
// own buffer: one memcpy per damaged rect, no engine call and no full copy.

import Foundation

/// One frame the engine has already painted and copied.
struct EngineFrame {
    /// A damaged rect of the frame, with its rows copied compactly.
    struct Piece {
        let rect: DamageRect
        /// Byte offset of this rect's first row in `pixels`.
        let offset: Int
        /// `rect.width * 4`: the rows are compact, not the surface stride.
        let bytesPerRow: Int
    }

    let width: UInt32
    let height: UInt32
    /// A whole-surface copy, or nil when `pieces` carries the damage.
    let whole: Data?
    /// The rects that changed. Empty means nothing changed.
    let pieces: [Piece]
    /// Compact rows for `pieces`, in order.
    let pixels: Data
    /// How far the frame scrolled, in device pixels. Not zero means the caller
    /// cannot patch, so the frame was copied whole.
    let shift: Int32
    let textRunsJSON: String?
    /// The media elements of the frame's document, as JSON, so the shell can
    /// place its own player without a second engine round-trip (ADR 0066).
    let mediaJSON: String?
    let title: String
    let displayItems: Int
    let nodeCount: Int
    /// The caret's box in viewport CSS pixels, when an editable element holds
    /// the caret: where an input method points its candidate window.
    let caretRect: CGRect?
}

extension Page {
    /// Paint (when `paint`), read the frame's damage and copy its pixels, all in
    /// one engine job. The answer lands on the main queue; the caller never
    /// waits for it.
    ///
    /// `whole` copies the surface instead of its damaged rects: a view that holds
    /// no frame of this size cannot patch it. `viewport` sets the viewport first
    /// (that call paints), for a window that changed size.
    func frameAsync(
        paint: Bool,
        whole: Bool = false,
        viewport: (width: UInt32, height: UInt32, scale: Float)? = nil,
        completion: @escaping (EngineFrame?) -> Void
    ) {
        guard let handle, let engine = engine.raw else {
            completion(nil)
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let frame = Self.capture(
                handle: handle,
                engine: engine,
                paint: paint,
                whole: whole,
                viewport: viewport
            )
            DispatchQueue.main.async { done.value(frame) }
        }
    }

    /// One engine job: the render, the damage read and the pixel copy. None of
    /// them may be split, or the rects describe a frame the pixels no longer do
    /// (ADR 0055 D6).
    private static func capture(
        handle: OpaquePointer,
        engine: OpaquePointer,
        paint: Bool,
        whole: Bool,
        viewport: (width: UInt32, height: UInt32, scale: Float)?
    ) -> EngineFrame? {
        if let viewport {
            // The resize paints the new surface; a second render here would paint
            // the same frame twice.
            _ = sf_page_set_viewport(
                engine, handle, viewport.width, viewport.height, viewport.scale
            )
        } else if paint {
            sf_page_render(handle)
        }
        let width = sf_page_width(handle)
        let height = sf_page_height(handle)
        guard width > 0, height > 0 else { return nil }
        let title = sf_page_title(handle).map { String(cString: $0) } ?? ""
        let runs = sf_page_text_runs_json(handle).map { String(cString: $0) }
        let media = mediaSnapshot(handle)
        let items = Int(sf_page_display_items(handle))
        let nodes = Int(sf_page_node_count(handle))
        // Read in the same job as the pixels, so the box is the caret this
        // frame painted and not the one before the last keystroke.
        let caret = caretRect(handle)
        let shift = sf_page_damage_shift(handle)
        var rects: [DamageRect] = []
        if !whole, shift == 0 {
            let count = Int(sf_page_damage_count(handle))
            rects.reserveCapacity(count)
            for index in 0..<count {
                var rect = SFRect()
                guard sf_page_damage_rect(handle, index, &rect).code == 0 else { continue }
                rects.append(
                    DamageRect(x: rect.x, y: rect.y, width: rect.width, height: rect.height)
                )
            }
        }
        if rects.isEmpty || shift != 0 {
            return frame(
                handle: handle, width: width, height: height, shift: shift,
                textRunsJSON: runs, mediaJSON: media, title: title, items: items, nodes: nodes,
                caret: caret
            )
        }
        var storage = Data()
        var pieces: [EngineFrame.Piece] = []
        for rect in rects {
            let bytesPerRow = Int(rect.width) * 4
            let bytes = bytesPerRow * Int(rect.height)
            let offset = storage.count
            storage.append(Data(count: bytes))
            let copied = storage.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return 0 }
                return sf_page_copy_pixels_rect(
                    handle, rect.x, rect.y, rect.width, rect.height, bytesPerRow,
                    base.advanced(by: offset).assumingMemoryBound(to: UInt8.self),
                    bytes
                )
            }
            // A refused rect would leave a partly patched frame, so the whole
            // surface is copied instead.
            guard copied == bytes else {
                return frame(
                    handle: handle, width: width, height: height, shift: shift,
                    textRunsJSON: runs, mediaJSON: media, title: title, items: items, nodes: nodes,
                    caret: caret
                )
            }
            pieces.append(.init(rect: rect, offset: offset, bytesPerRow: bytesPerRow))
        }
        return EngineFrame(
            width: width, height: height, whole: nil, pieces: pieces, pixels: storage,
            shift: shift, textRunsJSON: runs, mediaJSON: media, title: title,
            displayItems: items, nodeCount: nodes, caretRect: caret
        )
    }

    /// The whole surface as one frame.
    private static func frame(
        handle: OpaquePointer,
        width: UInt32,
        height: UInt32,
        shift: Int32,
        textRunsJSON: String?,
        mediaJSON: String?,
        title: String,
        items: Int,
        nodes: Int,
        caret: CGRect?
    ) -> EngineFrame? {
        let count = Int(width) * Int(height) * 4
        guard count > 0 else { return nil }
        var pixels = Data(count: count)
        let copied = pixels.withUnsafeMutableBytes { raw -> Int in
            guard let base = raw.baseAddress else { return 0 }
            return sf_page_copy_pixels(handle, base.assumingMemoryBound(to: UInt8.self), count)
        }
        guard copied == count else { return nil }
        return EngineFrame(
            width: width, height: height, whole: pixels, pieces: [], pixels: Data(),
            shift: shift, textRunsJSON: textRunsJSON, mediaJSON: mediaJSON,
            title: title, displayItems: items, nodeCount: nodes, caretRect: caret
        )
    }

    /// The caret box in viewport CSS pixels, or nil when no editable element
    /// holds the caret. Called on the engine thread, inside the frame job.
    private static func caretRect(_ handle: OpaquePointer) -> CGRect? {
        var x: Float = 0, y: Float = 0, width: Float = 0, height: Float = 0
        guard sf_page_caret_rect(handle, &x, &y, &width, &height) else { return nil }
        return CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(height))
    }

    /// The media elements of the document, as JSON, copied into Swift inside
    /// this engine job: the engine's string does not outlive the call.
    private static func mediaSnapshot(_ handle: OpaquePointer) -> String? {
        var json: UnsafeMutablePointer<CChar>?
        guard sf_page_media_json(handle, &json).code == 0, let json else { return nil }
        defer { sf_string_free(json) }
        return String(cString: json)
    }
}
