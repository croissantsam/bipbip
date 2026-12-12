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
    case io = 5
    case invalidArgument = 6
    /// The call came from a thread that did not create the engine (ADR 0045).
    case wrongThread = 7
    /// A load that was stopped (ADR 0054). Not an IO failure: nothing went
    /// wrong, the load stopped wanting the page.
    case cancelled = 8
}

/// A page lifecycle state surfaced from the engine.
///
/// Three cases, the three the engine enters (ADR 0049). The raw value is the
/// engine's stable label, so a state added to `PageState` needs a case here.
enum SFPageState: String {
    case created
    case navigating
    case closed

    init?(cstr: UnsafePointer<CChar>?) {
        guard let cstr else { return nil }
        self.init(rawValue: String(cString: cstr))
    }
}

/// One damaged rectangle of a frame, in device pixels (ADR 0055).
///
/// The engine reports what the last frame changed, so the view patches that
/// region into the buffer it already shows instead of copying the whole
/// surface — 16.4 MB at 2x for a 1280x800 viewport, per keystroke.
struct DamageRect: Equatable {
    var x: Int32
    var y: Int32
    var width: UInt32
    var height: UInt32

    /// The same rect in a view's points, for `setNeedsDisplay`.
    ///
    /// The engine counts y downwards from the top of the frame; an unflipped
    /// `NSView` counts it upwards from the bottom. Converting without the flip
    /// invalidates a region mirrored across the middle of the view, so the
    /// pixels that changed are never redrawn and unrelated ones are.
    func inView(scale: CGFloat, viewHeight: CGFloat) -> CGRect {
        let height = CGFloat(height) * scale
        return CGRect(x: CGFloat(x) * scale,
                      y: viewHeight - CGFloat(y) * scale - height,
                      width: CGFloat(width) * scale,
                      height: height)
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
    /// True while a job is on the thread: what `trySync` reads to stay away.
    private var running = false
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
            running = true
            lock.unlock()
            job()
            lock.lock()
            running = false
            lock.unlock()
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
        run(body, onlyIfFree: false)!
    }

    /// Run `body` on the engine thread only when that thread is free — no job
    /// running, none queued — and answer nil at once when it is busy.
    ///
    /// For work that is allowed to be skipped. `sync` waits behind whatever the
    /// engine is doing, which for a load is 0.6–2 s: a periodic check that used
    /// it would freeze its caller for the length of the load. This one either
    /// slips in between jobs or reports nothing.
    func trySync<T>(_ body: @escaping () -> T) -> T? {
        run(body, onlyIfFree: true)
    }

    /// Queue `body` and wait for it; with `onlyIfFree`, decline instead of
    /// queueing when the engine thread is busy.
    private func run<T>(_ body: @escaping () -> T, onlyIfFree: Bool) -> T? {
        if isCurrent { return body() }
        let done = NSCondition()
        var result: T?
        lock.lock()
        if onlyIfFree && (running || !jobs.isEmpty) {
            lock.unlock()
            return nil
        }
        jobs.append {
            result = body()
            done.lock()
            done.signal()
            done.unlock()
        }
        lock.signal()
        lock.unlock()
        done.lock()
        while result == nil { done.wait() }
        done.unlock()
        return result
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
    static func trySync<T>(_ body: @escaping () -> T) -> T? { EngineThread.shared.trySync(body) }
    static func async(_ body: @escaping () -> Void) { EngineThread.shared.async(body) }
}

/// RAII wrapper around the opaque `SFEngine` handle.
final class Engine {
    private var handle: OpaquePointer?

    init(userAgent: String, diagnostics: Bool) {
        #if DEBUG || SF_TESTS
        handle = Self.makeHandle(userAgent: userAgent, diagnostics: diagnostics, allowInProcess: true)
        #else
        handle = Self.makeHandle(userAgent: userAgent, diagnostics: diagnostics, allowInProcess: false)
        #endif
        if handle == nil {
            let msg = SFResult.lastError() ?? "unknown error"
            fatalError("Failed to create SwiftForge engine: \(msg)")
        }
    }

    #if DEBUG || SF_TESTS
    /// Test-only entry point: lets a test exercise the production refusal.
    init(userAgent: String, diagnostics: Bool, allowInProcess: Bool) {
        handle = Self.makeHandle(userAgent: userAgent, diagnostics: diagnostics, allowInProcess: allowInProcess)
        if handle == nil {
            let msg = SFResult.lastError() ?? "unknown error"
            fatalError("Failed to create SwiftForge engine: \(msg)")
        }
    }
    #endif

    private static func makeHandle(
        userAgent: String,
        diagnostics: Bool,
        allowInProcess: Bool
    ) -> OpaquePointer? {
        var start: OpaquePointer?
        SFEngineThread.sync {
            var cfg = SFEngineConfig()
            userAgent.withCString { ua in
                cfg.user_agent = ua
                cfg.diagnostics = diagnostics
                start = sf_engine_create(&cfg)
            }
            #if DEBUG || SF_TESTS
            if let start, allowInProcess {
                sf_engine_set_in_process_allowed(start, true)
            }
            #endif
        }
        return start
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
        let page = Page(engine: self, handle: raw)
        // A new page has no prompt handler until it is registered, and a page
        // without one is never granted a device request.
        page.installPermissionPromptHandler()
        return page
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

    var raw: OpaquePointer? { handle }
}

/// RAII wrapper around the opaque `SFPage` handle.
final class Page {
    // Held strongly: a page must never outlive the engine it renders through,
    // and the engine never holds its pages, so this cannot form a cycle.
    let engine: Engine
    private(set) var handle: OpaquePointer?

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

    /// Register the shell's permission prompts for this page.
    ///
    /// The FFI is thread-confined, so the registration runs on the engine
    /// thread like every other engine call. Without it a page's prompt never
    /// reaches the user, and a renderer page is therefore never granted
    /// anything (`macos/Shell/PermissionPrompt.swift`).
    func installPermissionPromptHandler() {
        guard let handle else { return }
        SFEngineThread.sync {
            PermissionPromptCoordinator.shared.attach(page: handle)
        }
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

    /// Tell the engine which colour scheme the system is in. The page's
    /// `prefers-color-scheme` rules and `matchMedia` follow it, and a loaded
    /// page repaints under the new scheme.
    func setColorScheme(dark: Bool) {
        guard let handle else { return }
        SFEngineThread.sync { _ = sf_page_set_color_scheme(handle, dark) }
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

    /// Write one IME composition update into the focused element: marked text
    /// replaces what the input method wrote before, and a commit ends the
    /// composition. True means an editable element took it.
    @discardableResult
    func compose(_ text: String, commit: Bool) -> Bool {
        guard let handle else { return false }
        return SFEngineThread.sync {
            text.withCString { sf_page_composition(handle, $0, commit) }
        }
    }


    /// Re-run the full pipeline (style, layout, raster) to advance time-based
    /// CSS animations. Costs tens of milliseconds on a real page.
    func render() {
        guard let handle else { return }
        SFEngineThread.sync { sf_page_render(handle) }
    }


    /// Whether the page wants a frame at this host time, in milliseconds
    /// (`CACurrentMediaTime` × 1000). True means a render is worth its tens of
    /// milliseconds: an animation, an animation frame or a due timer. False
    /// means the host can drop the tick and ask at the next one (ADR 0055 D1).
    func frameDue(atMilliseconds now: Double) -> Bool {
        guard let handle else { return false }
        // A busy engine is a page that already has a frame in flight, so a beat
        // it cannot answer is a beat with nothing to draw. Waiting here would
        // freeze the window behind whatever frame the engine is running.
        return SFEngineThread.trySync { sf_page_frame_due(handle, now) } ?? false
    }

    /// Tell the page whether its window is on screen. A hidden page is not
    /// drawn, but its timers still fire (ADR 0055 D1).
    func setVisible(_ visible: Bool) {
        guard let handle else { return }
        SFEngineThread.sync { sf_page_set_visible(handle, visible) }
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

    /// What the last frame changed, and how far it scrolled, in device pixels.
    ///
    /// Both are read in one engine job, so no render can land between the rects
    /// and the shift and leave the caller describing a different frame. An empty
    /// list means the pixels did not move: the view already shows that frame.
    func damage() -> (rects: [DamageRect], shift: Int32) {
        guard let handle else { return ([], 0) }
        return SFEngineThread.sync {
            let count = sf_page_damage_count(handle)
            var rects: [DamageRect] = []
            rects.reserveCapacity(count)
            for index in 0..<count {
                var rect = SFRect()
                guard sf_page_damage_rect(handle, index, &rect).code == 0 else { continue }
                rects.append(DamageRect(x: rect.x, y: rect.y,
                                        width: rect.width, height: rect.height))
            }
            return (rects, sf_page_damage_shift(handle))
        }
    }

    /// Paint, then read and copy the frame's damage, in one engine job
    /// (ADR 0055 D6, the strong form).
    ///
    /// Input calls mutate and stop painting, so this is what makes a keystroke
    /// run style and layout once: the frame it patches is the frame it painted,
    /// and nothing can render between them. `dst` is the frame buffer, `stride`
    /// its row size; each rect is patched at its own corner. `bytes == 0` means
    /// nothing was patched — an unchanged frame, a scroll, or a refused rect —
    /// and the caller blits the frame whole.
    func renderDamage(
        into dst: UnsafeMutableRawPointer, stride: Int, capacity: Int = 32
    ) -> (rects: [DamageRect], shift: Int32, bytes: Int) {
        guard let handle else { return ([], 0, 0) }
        return SFEngineThread.sync {
            var rects = [SFRect](repeating: SFRect(), count: capacity)
            var shift: Int32 = 0
            let outLen = stride * Int(sf_page_height(handle))
            var damage = SFRenderDamage()
            rects.withUnsafeMutableBufferPointer { buffer in
                damage = sf_page_render_damage(
                    handle, stride, dst, outLen, buffer.baseAddress, capacity, &shift
                )
            }
            let patched = rects.prefix(Int(damage.count)).map {
                DamageRect(x: $0.x, y: $0.y, width: $0.width, height: $0.height)
            }
            return (patched, damage.shift, Int(damage.bytes))
        }
    }

    /// Read what the last frame changed and copy those rects into `dst`, in one
    /// engine job, without painting anything.
    ///
    /// `dst` is the frame buffer, `stride` its row size in bytes; each rect is
    /// patched at its own corner. Answers what was patched and how far the frame
    /// scrolled — `shift` is not zero when the whole frame moved, and then
    /// nothing is copied: the caller blits the frame whole.
    ///
    /// Reading the damage and copying it must not be two calls. Between them
    /// another job can render, and the rects would then describe a different
    /// frame than the pixels copied from it.
    func copyDamage(
        into dst: UnsafeMutableRawPointer, stride: Int
    ) -> (rects: [DamageRect], shift: Int32) {
        guard let handle else { return ([], 0) }
        return SFEngineThread.sync {
            let shift = sf_page_damage_shift(handle)
            let count = sf_page_damage_count(handle)
            var rects: [DamageRect] = []
            rects.reserveCapacity(count)
            for index in 0..<count {
                var rect = SFRect()
                guard sf_page_damage_rect(handle, index, &rect).code == 0 else { continue }
                rects.append(DamageRect(x: rect.x, y: rect.y,
                                        width: rect.width, height: rect.height))
            }
            // A scroll moved every row: the caller blits the frame whole, so a
            // band copied now would be work on pixels it discards.
            guard shift == 0, stride > 0, !rects.isEmpty else { return (rects, shift) }
            var copied: [DamageRect] = []
            copied.reserveCapacity(rects.count)
            for rect in rects {
                guard rect.width > 0, rect.height > 0 else { continue }
                let needed = (Int(rect.height) - 1) * stride + Int(rect.width) * 4
                let bytes = Int(rect.width) * 4 * Int(rect.height)
                let origin = Int(rect.y) * stride + Int(rect.x) * 4
                let n = sf_page_copy_pixels_rect(
                    handle, rect.x, rect.y, rect.width, rect.height, stride,
                    dst.advanced(by: origin).assumingMemoryBound(to: UInt8.self), needed
                )
                // A refused rect leaves a partly patched buffer, so the answer
                // is empty: the caller blits the frame whole, which repairs it.
                guard n == bytes else { return ([], 0) }
                copied.append(rect)
            }
            return (copied, shift)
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

    /// The navigation a click asked for: where to go, the referrer policy the
    /// link named (`no-referrer` for `rel="noreferrer"`), and its `target`
    /// (`_blank` or a name for a link that asks for a new tab), if any.
    struct ClickNavigation {
        let url: String
        let referrerPolicy: String?
        let target: String?

        /// Whether the shell opens this link in a tab: `_blank` or a name (the
        /// shell keeps no named browsing contexts). `_self`, `_parent` and
        /// `_top` stay in the current page.
        var opensInNewTab: Bool {
            guard let target, !target.isEmpty else { return false }
            switch target.lowercased() {
            case "_self", "_parent", "_top": return false
            default: return true
            }
        }
    }

    /// Move the pointer to a viewport point (CSS px, top-left origin): `:hover`
    /// follows it and the link there (if any) comes back. True when the engine
    /// repainted. One round-trip per move, in process or out.
    func pointer(x: Float, y: Float) -> (changed: Bool, link: ClickNavigation?) {
        guard let handle else { return (false, nil) }
        // A hover is state, not a command: a move the engine cannot take now is
        // a move the next one re-asks. It must never wait for a frame.
        let answer: (Bool, ClickNavigation?)? = SFEngineThread.trySync {
            var navigation = SFNavigation(url: nil, referrer_policy: nil, target: nil)
            let changed = sf_page_pointer(handle, x, y, &navigation)
            guard let target = navigation.url else { return (changed, nil) }
            return (changed, Self.navigation(from: navigation, url: String(cString: target)))
        }
        guard let (changed, link) = answer else { return (false, nil) }
        return (changed, link)
    }


    /// The navigation a click query answers with. `ask` is either
    /// `sf_page_click_navigation` (follow) or `sf_page_click_new_tab` (resolve
    /// without following, including inside an isolated frame).
    private func clicked(
        x: Float,
        y: Float,
        _ ask: @escaping (OpaquePointer?, Float, Float, UnsafeMutablePointer<SFNavigation>?) -> Bool
    ) -> ClickNavigation? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            var navigation = SFNavigation(url: nil, referrer_policy: nil, target: nil)
            guard ask(handle, x, y, &navigation),
                  let target = navigation.url
            else { return nil }
            return Self.navigation(from: navigation, url: String(cString: target))
        }
    }

    /// The link a new-tab click (⌘-click, middle click) would open at a point,
    /// resolved without following it — including inside an isolated frame.
    func newTabClick(x: Float, y: Float) -> ClickNavigation? {
        clicked(x: x, y: y, sf_page_click_new_tab)
    }

    /// Hit-test a viewport point (CSS px, top-left origin) and follow any link
    /// there, reporting the whole navigation the page asked for.
    func click(x: Float, y: Float) -> ClickNavigation? {
        clicked(x: x, y: y, sf_page_click_navigation)
    }

    /// The strings behind an `SFNavigation`, or nil for an empty URL. The
    /// pointers are thread-local and only valid until the next FFI call, so the
    /// conversion happens inside the engine-thread closure.
    static func navigation(from c: SFNavigation, url: String) -> ClickNavigation? {
        guard !url.isEmpty else { return nil }
        return ClickNavigation(
            url: url,
            referrerPolicy: c.referrer_policy.map { String(cString: $0) },
            target: c.target.map { String(cString: $0) }
        )
    }

    func textRunsJSON() -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            guard let p = sf_page_text_runs_json(handle) else { return nil }
            return String(cString: p)
        }
    }

    /// The document's title (empty when it has none).
    var title: String {
        guard let handle else { return "" }
        return SFEngineThread.sync {
            guard let p = sf_page_title(handle) else { return "" }
            return String(cString: p)
        }
    }

    /// The URL of the history entry the page is showing: a history step loads an
    /// entry without committing one, so this is where the page went.
    func currentURL() -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            guard let p = sf_page_current_url(handle) else { return nil }
            return String(cString: p)
        }
    }

    /// One non-blocking liveness check for an idle page: it reads what the
    /// renderer already sent and asks the OS about the child, without waiting
    /// for a frame or laying anything out. True means the page has news — its
    /// renderer is gone, a limit was crossed, the crash page painted.
    @discardableResult
    func pollIdle() -> Bool {
        guard let handle else { return false }
        // A skipped beat is a beat with no news: the engine is busy with work
        // that pumps the same page anyway, and the next check is 0.5 s away.
        return SFEngineThread.trySync { sf_page_poll_idle(handle) } ?? false
    }

    /// The renderer process behind this page, or 0 when it renders in-process.
    /// 0 means there is no child to name — and so nothing safe to signal.
    var rendererPid: UInt32 {
        guard let handle else { return 0 }
        return SFEngineThread.sync { sf_page_renderer_pid(handle) }
    }

    /// Why the renderer was killed, while its crash page is on screen: a limit
    /// the browser enforced, a crash or a hang.
    func crashReason() -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            guard let p = sf_page_crash_reason(handle) else { return nil }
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

    /// The accessibility tree of the document on screen, as JSON, or nil when
    /// the page has no document (the engine refuses that case).
    ///
    /// The string is allocated by the engine and freed here, inside the same
    /// engine-thread call: no engine memory outlives the call, and the caller
    /// gets an ordinary Swift value read on whichever thread it likes.
    func accessibilityJSON() -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            var json: UnsafeMutablePointer<CChar>?
            guard sf_page_accessibility_json(handle, &json).code == 0, let json else {
                return nil
            }
            defer { sf_string_free(json) }
            return String(cString: json)
        }
    }

    /// Every match of `query` in the text the page paints, as JSON, or nil when
    /// the call fails. Empty query, empty match list.
    func findJSON(_ query: String) -> String? {
        guard let handle else { return nil }
        return SFEngineThread.sync {
            var json: UnsafeMutablePointer<CChar>?
            let status = query.withCString { sf_page_find_json(handle, $0, &json) }
            guard status.code == 0, let json else { return nil }
            defer { sf_string_free(json) }
            return String(cString: json)
        }
    }

    /// Stream `url` into the file at `path`, reporting the running total as the
    /// bytes land. Answers the number of bytes written, or why it failed.
    ///
    /// Runs on the engine thread, from whichever queue the caller used: the
    /// engine may only be touched there.
    ///
    /// A partial file is removed by the engine, so a failure never leaves
    /// something that looks complete. The request is a plain `GET`: it carries
    /// no cookies and no referrer, so a site that needs a session answers with
    /// its sign-in page.
    func download(
        url: String,
        to path: String,
        onProgress: ((UInt64) -> Void)? = nil
    ) -> Result<UInt64, DownloadFailure> {
        guard let handle else { return .failure(DownloadFailure("invalid handle")) }
        let box = DownloadProgressBox(onProgress)
        var bytes: UInt64 = 0
        var code: Int32 = -1
        let userData = Unmanaged.passUnretained(box).toOpaque()
        // The ABI is thread-confined (ADR 0045), so the call hops to the engine
        // thread whatever queue the shell called it from. The call blocks that
        // thread while the bytes arrive; the progress callback moves to the main
        // queue, so the sheet still follows the download.
        SFEngineThread.sync {
            url.withCString { target in
                path.withCString { destination in
                    code = sf_page_download(handle, target, destination, downloadTick, userData, &bytes).code
                }
            }
        }
        guard code == 0 else {
            return .failure(DownloadFailure(SFResult.lastError() ?? "download failed"))
        }
        return .success(bytes)
    }

    /// Why a download failed: the engine's own message, which names the URL, the
    /// status it answered or the file it could not write.
    struct DownloadFailure: Error, Equatable {
        let message: String

        init(_ message: String) { self.message = message }
    }

    /// Holds the shell's progress closure while the engine calls it. Unmanaged
    /// rather than `@convention(c)`: a C function pointer cannot capture.
    final class DownloadProgressBox {
        let progress: ((UInt64) -> Void)?
        init(_ progress: ((UInt64) -> Void)?) { self.progress = progress }
    }

    func state() -> SFPageState? {
        guard let handle, let eng = engine.raw else { return nil }
        return SFEngineThread.sync { SFPageState(cstr: sf_page_state(eng, handle)) }
    }
}

/// The C progress callback of a download. `userData` is a
/// `Page.DownloadProgressBox` that the call passing it keeps alive, so the box
/// is unretained here; the engine only calls it during that call.
private func downloadTick(
    userData: UnsafeMutableRawPointer?,
    page: OpaquePointer?,
    received: UInt64
) {
    guard let userData else { return }
    let box = Unmanaged<Page.DownloadProgressBox>.fromOpaque(userData).takeUnretainedValue()
    box.progress?(received)
}
