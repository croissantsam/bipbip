// AppDelegate.swift — application lifecycle for the SwiftForge shell.

import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var window: NSWindow!
    private var engine: Engine!
    private var viewController: BrowserViewController!

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Without a main menu AppKit has no key equivalents (⌘Q, ⌘W, ⌘C …).
        NSApp.mainMenu = AppMainMenu.build()

        engine = Engine(userAgent: "SwiftForge/0.1 (Macintosh; Apple Silicon)", diagnostics: true)

        // Size the window to the main screen's visible area (so the whole
        // page fits without being clipped on smaller displays).
        let visible = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)
        let w = min(1280.0, visible.width - 20.0)
        let h = min(800.0, visible.height - 20.0)
        let contentRect = NSRect(x: 0, y: 0, width: w, height: h)
        window = NSWindow(
            contentRect: contentRect,
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "SwiftForge"
        window.center()

        // `SF_HOME` opens another document first; the smoke check points it at
        // a local file so the run needs no network.
        let home = ProcessInfo.processInfo.environment["SF_HOME"]
            ?? BrowserViewController.homeURL
        viewController = BrowserViewController(engine: engine, home: home)
        window.contentViewController = viewController

        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}