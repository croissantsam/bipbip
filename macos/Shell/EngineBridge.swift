// EngineBridge.swift — Swift wrapper over the SwiftForge C ABI.
//
// The shell talks to the engine only through this file. No engine internals
// leak into UI code.
//
// Threading: the engine is single-threaded by construction (its Rust objects
// hold `Rc`s and are `!Send`), so every FFI call runs on one serial queue. The
// main thread calls into it synchronously only for cheap operations (reads,
// scrolling, pixel copies); loads run asynchronously on that queue so the
// window never blocks on the network or on style/layout/JS.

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

/// A value handed to another queue. Used only for closures the engine queue
/// runs; the engine itself is not shared, the queue serializes it.
struct UncheckedSendable<T>: @unchecked Sendable {
    let value: T
}

/// The engine's owning thread.
///
/// A dedicated thread with a large stack: the engine's JS interpreter recurses
/// deeply while running page scripts (a plain dispatch worker's stack overflows
/// and faults), and the engine itself must be used by exactly one thread.
final class EngineThread: @unchecked Sendable {
    private let lock = NSCondition()
    private var jobs: [() -> Void] = []
    private var stopped = false
    private static let currentKey = "com.swiftforge.engine.current"

    static let shared = EngineThread()

    private init() {
        let thread = Thread { [weak self] in self?.loop() }
        // Page scripts recurse far deeper than the 512 KB dispatch workers get.
        thread.stackSize = 64 * 1024 * 1024
        thread.name = "swiftforge.engine"
        thread.start()
    }

    private func loop() {
        Thread.current.threadDictionary[Self.currentKey] = true
        while true {
            lock.lock()
            while jobs.isEmpty && !stopped { lock.wait() }
            if jobs.isEmpty && stopped { lock.unlock(); return }
            let job = jobs.removeFirst()
            lock.unlock()
            job()
        }
    }

    /// True when the caller is already running on the engine thread.
    var isCurrent: Bool { Thread.current.threadDictionary[Self.currentKey] != nil }

    private func submit(_ body: @escaping () -> Void) {
        lock.lock()
        jobs.append(body)
        lock.signal()
        lock.unlock()
    }

    /// Run `body` on the engine thread, inline if already there.
    func sync<T>(_ body: @escaping () -> T) -> T {
        if isCurrent { return body() }
        let done = NSCondition()
        var result: T?
        submit {
            result = body()
            done.lock()
            done.signal()
            done.unlock()
        }
        done.lock()
        while result == nil { done.wait() }
        done.unlock()
        return result!
    }

    /// Run `body` on the engine thread without waiting for it.
    func async(_ body: @escaping () -> Void) {
        let box = UncheckedSendable(value: body)
        submit { box.value() }
    }
}

/// Shorthand used throughout this file.
enum SFEngineThread {
    static var isCurrent: Bool { EngineThread.shared.isCurrent }
    static func sync<T>(_ body: @escaping () -> T) -> T { EngineThread.shared.sync(body) }
    static func async(_ body: @escaping () -> Void) { EngineThread.shared.async(body) }
}

/// RAII wrapper around the opaque `SFEngine` handle.
final class Engine {
    private var handle: OpaquePointer?

    init(userAgent: String, diagnostics: Bool) {
        SFEngineThread.sync {
            var cfg = SFEngineConfig()
            userAgent.withCString { ua in
                cfg.user_agent = ua
                cfg.diagnostics = diagnostics
                self.handle = sf_engine_create(&cfg)
            }
        }
        if handle == nil {
            let msg = SFResult.lastError() ?? "unknown error"
            fatalError("Failed to create SwiftForge engine: \(msg)")
        }
    }

    deinit {
        guard let eng = handle else { return }
        SFEngineThread.sync { sf_engine_destroy(eng) }
    }

    func makePage() -> Page {
        let eng = self.handle
        let raw: OpaquePointer? = SFEngineThread.sync {
            guard let eng else { return nil }
            return sf_page_create(eng)
        }
        guard let raw else {
            fatalError("sf_page_create failed: \(SFResult.lastError() ?? "unknown")")
        }
        return Page(engine: self, handle: raw)
    }

    func pageCount() -> Int {
        let eng = self.handle
        return SFEngineThread.sync {
            guard let eng else { return 0 }
            return sf_engine_page_count(eng)
        }
    }

    func pollEvents() {
        let eng = self.handle
        SFEngineThread.sync {
            guard let eng else { return }
            _ = sf_engine_poll_events(eng)
        }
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
        let st: SFStatus = SFEngineThread.sync {
            self.handle = nil
            return SFStatus(rawValue: sf_page_destroy(eng, handle).code) ?? .internalError
        }
        if st != .ok {
            NSLog("sf_page_destroy failed: \(SFResult.lastError() ?? "unknown")")
        }
    }

    func loadURL(_ url: String) -> SFResult {
        guard let handle, let eng = engine.raw else { return SFResult(code: .invalidHandle) }
        let code: Int32 = SFEngineThread.sync {
            url.withCString { sf_page_load_url(eng, handle, $0).code }
        }
        return SFResult(code: SFStatus(rawValue: code) ?? .internalError)
    }

    /// Load a URL on the engine queue and report the failure message (nil on
    /// success) back on the main thread. The window stays responsive.
    func loadURLAsync(_ url: String, completion: @escaping (String?) -> Void) {
        guard let handle, let eng = engine.raw else {
            completion("invalid handle")
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let st = url.withCString { sf_page_load_url(eng, handle, $0) }
            let failure = st.code == 0 ? nil : (SFResult.lastError() ?? "navigation failed")
            DispatchQueue.main.async { done.value(failure) }
        }
    }

    /// Load a URL under the referrer policy its navigation named (`no-referrer`
    /// for `rel="noreferrer"`); nil keeps the engine default.
    func loadURLAsync(
        _ url: String,
        referrerPolicy: String?,
        completion: @escaping (String?) -> Void
    ) {
        guard let handle, let eng = engine.raw else {
            completion("invalid handle")
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            var code: Int32?
            url.withCString { target in
                if let policy = referrerPolicy {
                    policy.withCString { policyPtr in
                        code = sf_page_load_url_with_referrer_policy(
                            eng, handle, target, policyPtr
                        ).code
                    }
                } else {
                    code = sf_page_load_url_with_referrer_policy(eng, handle, target, nil).code
                }
            }
            let failure = (code ?? -1) == 0 ? nil : (SFResult.lastError() ?? "navigation failed")
            DispatchQueue.main.async { done.value(failure) }
        }
    }

    /// Load a local file path directly.
    func loadFile(_ path: String) -> SFResult {
        guard let handle, let eng = engine.raw else { return SFResult(code: .invalidHandle) }
        let code: Int32 = SFEngineThread.sync {
            path.withCString { sf_page_load_file(eng, handle, $0).code }
        }
        return SFResult(code: SFStatus(rawValue: code) ?? .internalError)
    }

    func loadFileAsync(_ path: String, completion: @escaping (String?) -> Void) {
        guard let handle, let eng = engine.raw else {
            completion("invalid handle")
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let st = path.withCString { sf_page_load_file(eng, handle, $0) }
            let failure = st.code == 0 ? nil : (SFResult.lastError() ?? "load failed")
            DispatchQueue.main.async { done.value(failure) }
        }
    }

    /// History navigation, off the main thread.
    func goBackAsync(completion: @escaping (Bool) -> Void) {
        guard let handle, let eng = engine.raw else {
            completion(false)
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let ok = sf_page_go_back(eng, handle).code == 0
            DispatchQueue.main.async { done.value(ok) }
        }
    }

    /// Reload the current history entry on the engine queue, reporting the
    /// failure message (nil on success) back on the main thread.
    func reloadAsync(completion: @escaping (String?) -> Void) {
        guard let handle else {
            completion("invalid handle")
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let st = sf_page_reload(handle)
            let failure = st.code == 0 ? nil : (SFResult.lastError() ?? "reload failed")
            DispatchQueue.main.async { done.value(failure) }
        }
    }

    func goForwardAsync(completion: @escaping (Bool) -> Void) {
        guard let handle, let eng = engine.raw else {
            completion(false)
            return
        }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let ok = sf_page_go_forward(eng, handle).code == 0
            DispatchQueue.main.async { done.value(ok) }
        }
    }

    /// Whether this page renders in its own process (ADR 0010).
    var isRemote: Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { sf_page_is_remote(handle) }
    }

    /// Turn out-of-process cross-site frames on for the documents loaded after
    /// this call. Only a page running out of process can isolate its frames;
    /// the in-process engine keeps rendering them itself and returns false.
    @discardableResult
    func setFrameIsolation(_ enabled: Bool) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync {
            sf_page_set_frame_isolation(handle, enabled).code == 0
        }
    }

    /// How many cross-site frames are composited from their own processes.
    var childFrames: Int {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_child_frames(handle) }
    }

    func setViewport(width: UInt32, height: UInt32, scale: Float) {
        guard let handle, let eng = engine.raw else { return }
        SFEngineThread.sync {
            _ = sf_page_set_viewport(eng, handle, width, height, scale)
        }
    }

    /// Set the vertical scroll offset (CSS pixels) and re-render. The engine
    /// re-rasterizes its cached layout, so this is safe to call per event.
    func setScroll(_ y: Float) {
        guard let handle else { return }
        SFEngineThread.sync { sf_page_set_scroll(handle, y) }
    }

    /// Scroll the isolated cross-site frame under a point (CSS px) by `dy` CSS
    /// pixels. True means a frame took the wheel, so the page must not move.
    @discardableResult
    func scrollChild(x: Float, y: Float, dy: Float) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { sf_page_scroll_child(handle, x, y, dy) }
    }

    /// Deliver one key to the page's focused element: a printable character, or
    /// a named key (`Backspace`, `Enter`, `Escape`, arrows). True means a text
    /// control took it, so the shell has nothing left to do with the key. When
    /// the last click went into an isolated cross-site frame, the key goes there.
    @discardableResult
    func key(_ key: String) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { key.withCString { sf_page_key(handle, $0) } }
    }

    /// Re-run the full pipeline (style, layout, raster) to advance time-based
    /// CSS animations. Costs tens of milliseconds on a real page.
    func render() {
        guard let handle else { return }
        SFEngineThread.sync { sf_page_render(handle) }
    }

    /// Whether the page currently has a running CSS animation.
    var hasAnimations: Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { sf_page_has_animations(handle) }
    }

    /// Current vertical scroll offset in CSS pixels.
    var scrollY: Float {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_scroll_y(handle) }
    }

    /// Full scrollable content height in CSS pixels.
    var contentHeight: Float {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_content_height(handle) }
    }

    var pixelWidth: UInt32 {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_width(handle) }
    }

    var pixelHeight: UInt32 {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_height(handle) }
    }

    var nodeCount: Int {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_node_count(handle) }
    }

    var displayItems: Int {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_display_items(handle) }
    }

    /// Copy the rendered RGBA pixels into `dst` (needs `width*height*4` bytes).
    /// The caller owns the buffer, so a host can reuse one per frame instead of
    /// allocating, filling and copying an 18 MB array at 2x.
    func copyPixels(into dst: UnsafeMutableRawPointer, capacity: Int) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync {
            let count = Int(sf_page_width(handle)) * Int(sf_page_height(handle)) * 4
            guard count > 0, count <= capacity else { return false }
            let n = sf_page_copy_pixels(handle, dst.assumingMemoryBound(to: UInt8.self), count)
            return n == count
        }
    }

    /// Evaluate a script; returns the result as a string.
    func evalString(_ src: String) -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            guard let p = sf_page_eval_string(handle, src) else { return nil }
            return String(cString: p)
        }
    }

    func evalNumber(_ src: String) -> Double {
        guard let handle else { return 0 }
        return SFEngineThread.sync {
            src.withCString { sf_page_eval_number(handle, $0) }
        }
    }

    /// Dispatch a DOM event to a node id.
    func dispatch(nodeId: UInt32, type: String) {
        guard let handle else { return }
        SFEngineThread.sync {
            _ = type.withCString { sf_page_dispatch_event(handle, nodeId, $0) }
        }
    }

    /// The navigation a click asked for: where to go, and the referrer policy
    /// the link named (`no-referrer` for `rel="noreferrer"`), if any.
    struct ClickNavigation {
        let url: String
        let referrerPolicy: String?
    }

    /// Move the pointer to a viewport point (CSS px, top-left origin): `:hover`
    /// follows it. Returns whether the engine repainted.
    func mouseMoved(x: Float, y: Float) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { sf_page_hover(handle, x, y) }
    }

    /// Hit-test a viewport point (CSS px, top-left origin) and follow any link
    /// there, reporting the whole navigation the page asked for.
    func click(x: Float, y: Float) -> ClickNavigation? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            var navigation = SFNavigation(url: nil, referrer_policy: nil)
            guard sf_page_click_navigation(handle, x, y, &navigation),
                  let target = navigation.url
            else { return nil }
            let url = String(cString: target)
            guard !url.isEmpty else { return nil }
            let policy = navigation.referrer_policy.map { String(cString: $0) }
            return ClickNavigation(url: url, referrerPolicy: policy)
        }
    }

    func textRunsJSON() -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            guard let p = sf_page_text_runs_json(handle) else { return nil }
            return String(cString: p)
        }
    }

    func goBack() -> Bool {
        guard let handle, let eng = engine.raw else { return false }
        return SFEngineThread.sync { sf_page_go_back(eng, handle).code == 0 }
    }

    func goForward() -> Bool {
        guard let handle, let eng = engine.raw else { return false }
        return SFEngineThread.sync { sf_page_go_forward(eng, handle).code == 0 }
    }

    func canGoBack() -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { sf_page_can_go_back(handle) }
    }

    func canGoForward() -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync { sf_page_can_go_forward(handle) }
    }

    func state() -> SFPageState? {
        guard let handle, let eng = engine.raw else { return nil }
        return SFEngineThread.sync { SFPageState(cstr: sf_page_state(eng, handle)) }
    }
}
