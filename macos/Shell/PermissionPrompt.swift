// PermissionPrompt.swift — the shell's side of a page's permission prompts.
//
// A page that asks for a position, the clipboard or a notification raises one
// prompt here. The user answers, and the answer travels back to the engine
// through `sf_page_resolve_permission` on the engine thread. Nothing is granted
// without this answer, and a refused prompt reads nothing and writes nothing.
//
// Wiring: `EngineBridge.swift`'s `Page` (owned by the shell stream) needs three
// lines, because `handle` is private to that file:
//
//     func setPermissionPromptHandler() {
//         guard let handle else { return }
//         PermissionPromptCoordinator.shared.attach(page: handle)
//     }
//
// and the window controller calls it once per page, right after `makePage()`.
//
// What this file does not do yet: a granted geolocation request answers with no
// fix — the engine then reports POSITION_UNAVAILABLE to the page. A position
// would come from CoreLocation, and that source is a later decision; inventing a
// position the browser did not measure would be worse than saying there is none.

import AppKit
import UserNotifications

/// Receives every prompt the engine raises for one page.
///
/// `@unchecked Sendable`: the set below is touched on the main thread only
/// (`attach` is called from the window controller, `present` runs on the main
/// queue), and the answer it sends back hops to the engine thread.
final class PermissionPromptCoordinator: @unchecked Sendable {
    static let shared = PermissionPromptCoordinator()

    /// Pages this coordinator registered, so a page is never attached twice.
    ///
    /// Touched on the engine thread only: `attach` is called from
    /// `Page.installPermissionPromptHandler`, inside the engine queue, because
    /// `sf_page_set_permission_handler` is thread-confined.
    private var attached: Set<OpaquePointer> = []

    private init() {}

    /// Register the prompt callback for `page`. Main thread; once per page.
    func attach(page: OpaquePointer) {
        guard !attached.contains(page) else { return }
        attached.insert(page)
        let status = sf_page_set_permission_handler(page, swiftForgePermissionCallback, nil)
        if status.code != 0 {
            NSLog("permission prompts unavailable: \(SFResult.lastError() ?? "unknown")")
        }
    }

    /// Forget `page` when its tab closes.
    func detach(page: OpaquePointer) {
        attached.remove(page)
    }

    /// Show one prompt on the main thread.
    fileprivate func present(
        page: OpaquePointer,
        requestID: UInt64,
        kind: String,
        origin: String,
        detail: String
    ) {
        let parts = detail.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: false)
            .map(String.init)
        let title = parts.first ?? ""
        let body = parts.count > 1 ? parts[1] : ""

        // A notification the origin may already show needs no prompt: post it.
        if kind == "notifications-shown" {
            Self.post(title: title, body: body)
            return
        }

        let alert = NSAlert()
        alert.messageText = Self.headline(for: kind, origin: origin)
        alert.informativeText = Self.explanation(for: kind, detail: detail)
        alert.addButton(withTitle: "Allow")
        alert.addButton(withTitle: "Block")
        let allowed = alert.runModal() == .alertFirstButtonReturn

        var payload: String?
        if allowed {
            switch kind {
            case "clipboard-read":
                // The engine keeps no clipboard: the text comes from here.
                payload = NSPasteboard.general.string(forType: .string)
            case "clipboard-write":
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(detail, forType: .string)
            case "notifications":
                Self.post(title: title, body: body)
            default:
                // Geolocation: no measured fix to send (see this file's header).
                payload = nil
            }
        }

        let answer = payload
        SFEngineThread.async {
            if let answer {
                answer.withCString { text in
                    _ = sf_page_resolve_permission(page, requestID, allowed, text)
                }
            } else {
                _ = sf_page_resolve_permission(page, requestID, allowed, nil)
            }
        }
    }

    /// Post one notification, once: the user allowed this origin to show them.
    private static func post(title: String, body: String) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        let request = UNNotificationRequest(
            identifier: UUID().uuidString,
            content: content,
            trigger: nil
        )
        UNUserNotificationCenter.current().add(request) { error in
            if let error {
                NSLog("notification not shown: \(error.localizedDescription)")
            }
        }
    }

    private static func headline(for kind: String, origin: String) -> String {
        let site = origin.isEmpty ? "This site" : origin
        switch kind {
        case "geolocation": return "\(site) wants to know your location."
        case "notifications": return "\(site) wants to show notifications."
        case "clipboard-read": return "\(site) wants to read your clipboard."
        case "clipboard-write": return "\(site) wants to change your clipboard."
        default: return "\(site) asks for permission."
        }
    }

    private static func explanation(for kind: String, detail: String) -> String {
        switch kind {
        case "clipboard-write": return "It will store:\n\(detail)"
        case "notifications": return "It will show:\n\(detail)"
        case "geolocation":
            return "The browser has no position source yet, so an allowed request reports that no position is available."
        default: return ""
        }
    }
}

/// The C callback the engine calls: hop to the main thread, where the prompt
/// runs, and answer from there.
private func swiftForgePermissionCallback(
    _ userData: UnsafeMutableRawPointer?,
    _ page: OpaquePointer?,
    _ requestID: UInt64,
    _ kind: UnsafePointer<CChar>?,
    _ origin: UnsafePointer<CChar>?,
    _ detail: UnsafePointer<CChar>?
) {
    guard let page else { return }
    let kind = kind.map { String(cString: $0) } ?? ""
    let origin = origin.map { String(cString: $0) } ?? ""
    let detail = detail.map { String(cString: $0) } ?? ""
    // The page handle is the engine's opaque pointer: it is only ever used from
    // the engine thread, and the prompt hands it back there to answer.
    let handle = UncheckedSendable(value: page)
    DispatchQueue.main.async {
        PermissionPromptCoordinator.shared.present(
            page: handle.value,
            requestID: requestID,
            kind: kind,
            origin: origin,
            detail: detail
        )
    }
}
