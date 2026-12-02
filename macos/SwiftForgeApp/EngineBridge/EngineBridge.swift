// EngineBridge.swift — Swift wrapper over the SwiftForge C ABI.
//
// The shell talks to the engine only through this file. No engine internals
// leak into UI code. The engine is thread-confined: all calls must happen on
// the main thread (the thread that created the engine).

import Foundation

/// Status codes mirrored from swiftforge_ffi (kept in sync with the C header).
enum SFStatus: Int32 {
    case ok = 0
    case invalidHandle = 1
    case invalidUtf8 = 2
    case unimplemented = 3
    case internalError = 4
}

/// A page lifecycle state surfaced from the engine.
enum SFPageState: String {
    case created
    case navigating
    case receivingResponse = "receiving_response"
    case parsing
    case domReady = "dom_ready"
    case stylesLayout = "styles_layout"
    case loadComplete = "load_complete"
    case interactive
    case suspended
    case closed

    init?(cstr: UnsafePointer<CChar>?) {
        guard let cstr else { return nil }
        self.init(rawValue: String(cString: cstr))
    }
}

/// Result of an FFI call that returns a status code.
struct SFResult {
    let code: SFStatus
    var ok: Bool { code == .ok }

    /// Last error message from the engine on this thread, if any.
    static func lastError() -> String? {
        guard let p = sf_engine_last_error() else { return nil }
        return String(cString: p)
    }
}

/// RAII wrapper around the opaque `SFEngine` handle.
final class Engine {
    private var handle: OpaquePointer?

    init(userAgent: String, diagnostics: Bool) {
        var cfg = SFEngineConfig()
        userAgent.withCString { ua in
            cfg.user_agent = ua
            cfg.diagnostics = diagnostics
            handle = sf_engine_create(&cfg)
        }
        if handle == nil {
            let msg = SFResult.lastError() ?? "unknown error"
            fatalError("Failed to create SwiftForge engine: \(msg)")
        }
    }

    deinit {
        if let handle { sf_engine_destroy(handle) }
    }

    func makePage() -> Page {
        guard let handle else { fatalError("engine already destroyed") }
        guard let raw = sf_page_create(handle) else {
            fatalError("sf_page_create failed: \(SFResult.lastError() ?? "unknown")")
        }
        return Page(engine: self, handle: raw)
    }

    func pageCount() -> Int {
        guard let handle else { return 0 }
        return sf_engine_page_count(handle)
    }

    func pollEvents() {
        guard let handle else { return }
        _ = sf_engine_poll_events(handle)
    }

    fileprivate var raw: OpaquePointer? { handle }
}

/// RAII wrapper around the opaque `SFPage` handle.
final class Page {
    private unowned let engine: Engine
    private var handle: OpaquePointer?

    fileprivate init(engine: Engine, handle: OpaquePointer) {
        self.engine = engine
        self.handle = handle
    }

    deinit {
        destroy()
    }

    private func destroy() {
        guard let handle, let eng = engine.raw else { return }
        let st = sf_page_destroy(eng, handle)
        self.handle = nil
        if st.code != SFStatus.ok.rawValue {
            NSLog("sf_page_destroy failed: \(SFResult.lastError() ?? "unknown")")
        }
    }

    func loadURL(_ url: String) -> SFResult {
        guard let handle, let eng = engine.raw else { return SFResult(code: .invalidHandle) }
        let st = url.withCString { sf_page_load_url(eng, handle, $0) }
        return SFResult(code: SFStatus(rawValue: st.code) ?? .internalError)
    }

    /// Load a local file path directly.
    func loadFile(_ path: String) -> SFResult {
        guard let handle, let eng = engine.raw else { return SFResult(code: .invalidHandle) }
        let st = path.withCString { sf_page_load_file(eng, handle, $0) }
        return SFResult(code: SFStatus(rawValue: st.code) ?? .internalError)
    }

    func setViewport(width: UInt32, height: UInt32, scale: Float) {
        guard let handle, let eng = engine.raw else { return }
        _ = sf_page_set_viewport(eng, handle, width, height, scale)
    }

    /// Set the vertical scroll offset (CSS pixels) and re-render. The engine
    /// re-rasterizes its cached layout, so this is safe to call per event.
    func setScroll(_ y: Float) {
        guard let handle else { return }
        sf_page_set_scroll(handle, y)
    }

    /// Re-run the full pipeline (style, layout, raster) to advance time-based
    /// CSS animations. Costs tens of milliseconds on a real page.
    func render() {
        guard let handle else { return }
        sf_page_render(handle)
    }

    /// Whether the page currently has a running CSS animation.
    var hasAnimations: Bool {
        guard let handle else { return false }
        return sf_page_has_animations(handle)
    }

    /// Current vertical scroll offset in CSS pixels.
    var scrollY: Float {
        guard let handle else { return 0 }
        return sf_page_scroll_y(handle)
    }

    /// Full scrollable content height in CSS pixels.
    var contentHeight: Float {
        guard let handle else { return 0 }
        return sf_page_content_height(handle)
    }

    var pixelWidth: UInt32 {
        guard let handle else { return 0 }
        return sf_page_width(handle)
    }

    var pixelHeight: UInt32 {
        guard let handle else { return 0 }
        return sf_page_height(handle)
    }

    var nodeCount: Int {
        guard let handle else { return 0 }
        return sf_page_node_count(handle)
    }

    var displayItems: Int {
        guard let handle else { return 0 }
        return sf_page_display_items(handle)
    }

    /// Copy rendered RGBA pixels into a newly allocated buffer.
    func copyPixels() -> [UInt8]? {
        guard let handle else { return nil }
        let w = pixelWidth, h = pixelHeight
        guard w > 0, h > 0 else { return nil }
        let count = Int(w * h * 4)
        var buf = [UInt8](repeating: 255, count: count)
        let n = buf.withUnsafeMutableBytes { raw -> Int in
            sf_page_copy_pixels(handle, raw.baseAddress?.assumingMemoryBound(to: UInt8.self), count)
        }
        return n == count ? buf : nil
    }

    /// Evaluate a script; returns the numeric result (0 on error).
    func evalString(_ src: String) -> String? {
        guard let handle else { return nil }
        guard let p = sf_page_eval_string(handle, src) else { return nil }
        return String(cString: p)
    }

    func evalNumber(_ src: String) -> Double {
        guard let handle else { return 0 }
        return src.withCString { sf_page_eval_number(handle, $0) }
    }

    /// Dispatch a DOM event to a node id.
    func dispatch(nodeId: UInt32, type: String) {
        guard let handle else { return }
        _ = type.withCString { sf_page_dispatch_event(handle, nodeId, $0) }
    }

    func textRunsJSON() -> String? {
        guard let handle else { return nil }
        guard let p = sf_page_text_runs_json(handle) else { return nil }
        return String(cString: p)
    }

    func goBack() -> Bool { guard let handle, let eng = engine.raw else { return false }; return sf_page_go_back(eng, handle).code == 0 }
    func goForward() -> Bool { guard let handle, let eng = engine.raw else { return false }; return sf_page_go_forward(eng, handle).code == 0 }
    func canGoBack() -> Bool { guard let handle else { return false }; return sf_page_can_go_back(handle) }
    func canGoForward() -> Bool { guard let handle else { return false }; return sf_page_can_go_forward(handle) }

    func state() -> SFPageState? {
        guard let handle, let eng = engine.raw else { return nil }
        return SFPageState(cstr: sf_page_state(eng, handle))
    }
}