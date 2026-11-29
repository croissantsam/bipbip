// AppDelegate.swift — application lifecycle for the SwiftForge shell.

import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var window: NSWindow!
    private var engine: Engine!
    private var viewController: BrowserViewController!

    func applicationDidFinishLaunching(_ notification: Notification) {
        engine = Engine(userAgent: "SwiftForge/0.1 (Macintosh; Apple Silicon)", diagnostics: true)

        let contentRect = NSRect(x: 0, y: 0, width: 1280, height: 800)
        window = NSWindow(
            contentRect: contentRect,
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "SwiftForge"
        window.center()

        viewController = BrowserViewController(engine: engine)
        window.contentViewController = viewController

        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}