// AppMainMenu.swift — the application's main menu.
//
// Without a menu AppKit has no key equivalents at all (⌘Q, ⌘W, ⌘C …), so this
// is what makes the shell feel like a Mac application. Every browser-specific
// item targets the responder chain: `BrowserViewController` implements the
// actions, so a menu item does the same thing as its toolbar button.

import AppKit

enum AppMainMenu {
    /// One entry the Signets menu lists. The menu is built from the store's
    /// list rather than holding the store, so it can be rebuilt when the list
    /// changes and tested without a file.
    struct BookmarkItem: Equatable {
        let id: Int
        let title: String
        let url: String
    }

    static func build(appName: String = "SwiftForge", bookmarks: [BookmarkItem] = []) -> NSMenu {
        let main = NSMenu()

        main.addItem(submenu(applicationMenu(appName), title: appName))
        main.addItem(submenu(fileMenu(), title: "File"))
        main.addItem(submenu(editMenu(), title: "Edit"))
        main.addItem(submenu(viewMenu(), title: "View"))
        main.addItem(submenu(bookmarksMenu(bookmarks), title: "Signets"))
        main.addItem(submenu(windowMenu(), title: "Window"))

        return main
    }

    /// The Signets menu: add the page on screen (⌘D), then the saved pages, then
    /// remove. Every browser command travels the responder chain, so
    /// `BrowserViewController` decides what is available ("grisés sans page").
    static func bookmarksMenu(_ bookmarks: [BookmarkItem]) -> NSMenu {
        let menu = NSMenu(title: "Signets")
        menu.addItem(item("Ajouter la page courante", #selector(BrowserViewController.addBookmark(_:)), "d"))
        if !bookmarks.isEmpty {
            menu.addItem(.separator())
            for bookmark in bookmarks {
                let entry = item(bookmark.title, #selector(BrowserViewController.openBookmark(_:)), "")
                entry.tag = bookmark.id
                entry.toolTip = bookmark.url
                menu.addItem(entry)
            }
        }
        menu.addItem(.separator())
        menu.addItem(item(
            "Supprimer le signet de la page courante",
            #selector(BrowserViewController.removeBookmarkForCurrentPage(_:)),
            ""
        ))
        return menu
    }

    private static func submenu(_ menu: NSMenu, title: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.submenu = menu
        return item
    }

    private static func applicationMenu(_ appName: String) -> NSMenu {
        let menu = NSMenu(title: appName)
        menu.addItem(item("About \(appName)", #selector(NSApplication.orderFrontStandardAboutPanel(_:)), ""))
        menu.addItem(.separator())
        menu.addItem(item("Hide \(appName)", #selector(NSApplication.hide(_:)), "h"))
        let hideOthers = item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h")
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        menu.addItem(hideOthers)
        menu.addItem(item("Show All", #selector(NSApplication.unhideAllApplications(_:)), ""))
        menu.addItem(.separator())
        menu.addItem(item("Quit \(appName)", #selector(NSApplication.terminate(_:)), "q"))
        return menu
    }

    private static func fileMenu() -> NSMenu {
        let menu = NSMenu(title: "File")
        menu.addItem(item("New Tab", #selector(BrowserViewController.newTab), "t"))
        let reopen = item(
            "Reopen Closed Tab",
            #selector(BrowserViewController.reopenClosedTab),
            "t"
        )
        reopen.keyEquivalentModifierMask = [.command, .shift]
        menu.addItem(reopen)
        menu.addItem(item("Close Tab", #selector(BrowserViewController.closeTab), "w"))
        menu.addItem(.separator())
        // Saving the page on screen: the engine streams it to disk, so a large
        // page costs a buffer rather than a window-sized blob.
        let download = item(
            "Download Page",
            #selector(BrowserViewController.downloadCurrentPage(_:)),
            "s"
        )
        download.keyEquivalentModifierMask = [.command, .option]
        menu.addItem(download)
        menu.addItem(.separator())
        // ⌘W belongs to the tab; closing the window it lives in is ⇧⌘W.
        let closeWindow = item("Close Window", #selector(NSWindow.performClose(_:)), "w")
        closeWindow.keyEquivalentModifierMask = [.command, .shift]
        menu.addItem(closeWindow)
        return menu
    }

    /// The standard editing commands, so the address bar and any future text
    /// field get Cut/Copy/Paste from the system.
    private static func editMenu() -> NSMenu {
        let menu = NSMenu(title: "Edit")
        menu.addItem(item("Undo", Selector(("undo:")), "z"))
        let redo = item("Redo", Selector(("redo:")), "z")
        redo.keyEquivalentModifierMask = [.command, .shift]
        menu.addItem(redo)
        menu.addItem(.separator())
        menu.addItem(item("Cut", #selector(NSText.cut(_:)), "x"))
        menu.addItem(item("Copy", #selector(NSText.copy(_:)), "c"))
        menu.addItem(item("Paste", #selector(NSText.paste(_:)), "v"))
        menu.addItem(item("Delete", #selector(NSText.delete(_:)), ""))
        menu.addItem(item("Select All", #selector(NSText.selectAll(_:)), "a"))
        menu.addItem(.separator())
        // Find commands travel the responder chain like every other browser
        // command: `BrowserViewController` owns the bar and the matches.
        let find = NSMenu(title: "Find")
        find.addItem(item("Find…", #selector(BrowserViewController.showFindBar), "f"))
        find.addItem(item("Find Next", #selector(BrowserViewController.findNext), "g"))
        let previous = item(
            "Find Previous",
            #selector(BrowserViewController.findPrevious),
            "g"
        )
        previous.keyEquivalentModifierMask = [.command, .shift]
        find.addItem(previous)
        let findEntry = NSMenuItem(title: "Find", action: nil, keyEquivalent: "")
        findEntry.submenu = find
        menu.addItem(findEntry)
        return menu
    }

    private static func viewMenu() -> NSMenu {
        let menu = NSMenu(title: "View")
        menu.addItem(item("Reload Page", #selector(BrowserViewController.reloadPressed), "r"))
        menu.addItem(item("Back", #selector(BrowserViewController.backPressed), "["))
        menu.addItem(item("Forward", #selector(BrowserViewController.forwardPressed), "]"))
        menu.addItem(.separator())
        // ⌘1…⌘9: ⌘9 is the last tab, as in every browser.
        for number in 1...9 {
            let tab = item(
                "Tab \(number)",
                #selector(BrowserViewController.selectTabNumber(_:)),
                "\(number)"
            )
            tab.tag = number
            menu.addItem(tab)
        }
        menu.addItem(.separator())
        let nextTab = item("Show Next Tab", #selector(BrowserViewController.selectNextTab), "\t")
        nextTab.keyEquivalentModifierMask = [.control]
        menu.addItem(nextTab)
        let previousTab = item(
            "Show Previous Tab",
            #selector(BrowserViewController.selectPreviousTab),
            "\t"
        )
        previousTab.keyEquivalentModifierMask = [.control, .shift]
        menu.addItem(previousTab)
        menu.addItem(.separator())
        // History and the download list attach to the one window controller, so
        // each is a sheet rather than a second window.
        menu.addItem(item("History…", #selector(BrowserViewController.showHistory(_:)), "y"))
        let downloads = item(
            "Downloads",
            #selector(BrowserViewController.showDownloads(_:)),
            "l"
        )
        downloads.keyEquivalentModifierMask = [.command, .option]
        menu.addItem(downloads)
        menu.addItem(.separator())
        let fullScreen = item("Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f")
        fullScreen.keyEquivalentModifierMask = [.command, .control]
        menu.addItem(fullScreen)
        return menu
    }

    private static func windowMenu() -> NSMenu {
        let menu = NSMenu(title: "Window")
        menu.addItem(item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"))
        menu.addItem(item("Zoom", #selector(NSWindow.performZoom(_:)), ""))
        menu.addItem(.separator())
        menu.addItem(item("Focus Address Bar", #selector(BrowserViewController.focusAddressBar), "l"))
        // The test target builds the menu without a running application.
        NSApp?.windowsMenu = menu
        return menu
    }

    private static func item(_ title: String, _ action: Selector?, _ key: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = nil // the responder chain
        return item
    }
}
