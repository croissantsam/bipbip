// PageAsync.swift — engine calls the shell makes without waiting.
//
// A page's input handler is page script: it can start a job that runs for
// seconds (Speedometer's "Start Test" does). The main thread must not wait for
// it, so these wrappers queue the call on the engine thread and answer on the
// main queue (ADR 0059). The synchronous twins stay in `EngineBridge` for tests
// and for work that is already off the main thread.

import Foundation

extension Page {
    /// Deliver one key off the main thread. Answers whether the page took it.
    func keyAsync(_ key: String, completion: @escaping (Bool) -> Void) {
        guard let handle else { completion(false); return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let taken = key.withCString { sf_page_key(handle, $0) }
            DispatchQueue.main.async { done.value(taken) }
        }
    }

    /// Write one IME update off the main thread. Answers whether an editable
    /// element took it.
    func composeAsync(_ text: String, commit: Bool, completion: @escaping (Bool) -> Void) {
        guard let handle else { completion(false); return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let taken = text.withCString { sf_page_composition(handle, $0, commit) }
            DispatchQueue.main.async { done.value(taken) }
        }
    }

    /// Start or extend a text selection by dragging from one view point to
    /// another, off the main thread. Answers whether an editable element took
    /// it. The points are the engine's (top-left origin, CSS pixels).
    func selectAsync(
        x0: Float, y0: Float, x1: Float, y1: Float, completion: @escaping (Bool) -> Void
    ) {
        guard let handle else { completion(false); return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let took = sf_page_select(handle, x0, y0, x1, y1)
            DispatchQueue.main.async { done.value(took) }
        }
    }

    /// Extend the current selection to a point, as a Shift+click does, off the
    /// main thread. Answers whether an editable element held a selection.
    func extendSelectionAsync(
        x: Float, y: Float, completion: @escaping (Bool) -> Void
    ) {
        guard let handle else { completion(false); return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            let took = sf_page_extend_selection(handle, x, y)
            DispatchQueue.main.async { done.value(took) }
        }
    }

    /// Click a point off the main thread. Answers the navigation the page asked
    /// for, or nil when the click was not on a link.
    func clickAsync(
        x: Float, y: Float, newTab: Bool, completion: @escaping (ClickNavigation?) -> Void
    ) {
        guard let handle else { completion(nil); return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            var navigation = SFNavigation(url: nil, referrer_policy: nil, target: nil)
            let found = newTab
                ? sf_page_click_new_tab(handle, x, y, &navigation)
                : sf_page_click_navigation(handle, x, y, &navigation)
            let answer: ClickNavigation? = {
                guard found, let url = navigation.url else { return nil }
                return Self.navigation(from: navigation, url: String(cString: url))
            }()
            DispatchQueue.main.async { done.value(answer) }
        }
    }

    /// Move the pointer off the main thread. Answers whether the page changed,
    /// and the link under the point. A replay after a load uses this: the engine
    /// may still be busy, and a hover must not be skipped on that account.
    func pointerAsync(
        x: Float, y: Float,
        completion: @escaping (Bool, ClickNavigation?) -> Void
    ) {
        guard let handle else { completion(false, nil); return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            var navigation = SFNavigation(url: nil, referrer_policy: nil, target: nil)
            let changed = sf_page_pointer(handle, x, y, &navigation)
            let link = navigation.url.flatMap {
                Self.navigation(from: navigation, url: String(cString: $0))
            }
            DispatchQueue.main.async { done.value(changed, link) }
        }
    }

    /// Tell the page whether its window is on screen, without waiting.
    func setVisibleAsync(_ visible: Bool) {
        guard let handle else { return }
        SFEngineThread.async { sf_page_set_visible(handle, visible) }
    }

    /// A scheme change restyles and repaints the page; the caller only needs the
    /// frame that follows.
    func setColorSchemeAsync(dark: Bool, completion: @escaping () -> Void) {
        guard let handle else { return }
        let done = UncheckedSendable(value: completion)
        SFEngineThread.async {
            sf_page_set_color_scheme(handle, dark)
            DispatchQueue.main.async { done.value() }
        }
    }
}
