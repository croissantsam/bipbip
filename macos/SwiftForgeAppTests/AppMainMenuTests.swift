// AppMainMenuTests.swift — the tab commands are reachable from the keyboard.

import XCTest

@testable import SwiftForge

@MainActor
final class AppMainMenuTests: XCTestCase {
    private func fileMenu() -> NSMenu? {
        AppMainMenu.build().items.first { $0.title == "File" }?.submenu
    }

    private func viewMenu() -> NSMenu? {
        AppMainMenu.build().items.first { $0.title == "View" }?.submenu
    }

    private func item(_ title: String, _ menu: NSMenu?) -> NSMenuItem? {
        menu?.items.first { $0.title == title }
    }

    func testTheFileMenuCarriesTheTabCommands() throws {
        let menu = try XCTUnwrap(fileMenu())

        let newTab = try XCTUnwrap(item("New Tab", menu))
        XCTAssertEqual(newTab.keyEquivalent, "t")
        XCTAssertEqual(newTab.keyEquivalentModifierMask, [.command])
        XCTAssertEqual(newTab.action, #selector(BrowserViewController.newTab))

        let closeTab = try XCTUnwrap(item("Close Tab", menu))
        XCTAssertEqual(closeTab.keyEquivalent, "w")
        XCTAssertEqual(closeTab.keyEquivalentModifierMask, [.command])
        XCTAssertEqual(closeTab.action, #selector(BrowserViewController.closeTab))
    }

    func testClosingTheWindowMovedToShiftCommandW() throws {
        let closeWindow = try XCTUnwrap(item("Close Window", fileMenu()))
        XCTAssertEqual(closeWindow.keyEquivalent, "w")
        XCTAssertEqual(closeWindow.keyEquivalentModifierMask, [.command, .shift])
        XCTAssertEqual(closeWindow.action, #selector(NSWindow.performClose(_:)))
    }

    func testReopeningAClosedTabIsShiftCommandT() throws {
        let reopen = try XCTUnwrap(item("Reopen Closed Tab", fileMenu()))
        XCTAssertEqual(reopen.keyEquivalent, "t")
        XCTAssertEqual(reopen.keyEquivalentModifierMask, [.command, .shift])
        XCTAssertEqual(reopen.action, #selector(BrowserViewController.reopenClosedTab))
        XCTAssertNil(reopen.target, "it travels the responder chain")
    }

    func testTheSignetsMenuSitsBetweenViewAndWindow() throws {
        let titles = AppMainMenu.build().items.map(\.title)
        let view = try XCTUnwrap(titles.firstIndex(of: "View"))
        let signets = try XCTUnwrap(titles.firstIndex(of: "Signets"))
        XCTAssertEqual(signets, view + 1)
    }

    func testTheViewMenuShowsTabsByNumber() throws {
        let menu = try XCTUnwrap(viewMenu())
        for number in 1...9 {
            let tab = try XCTUnwrap(item("Tab \(number)", menu))
            XCTAssertEqual(tab.keyEquivalent, "\(number)")
            XCTAssertEqual(tab.keyEquivalentModifierMask, [.command])
            XCTAssertEqual(tab.tag, number)
            XCTAssertEqual(tab.action, #selector(BrowserViewController.selectTabNumber(_:)))
            XCTAssertNil(tab.target, "it travels the responder chain")
        }
    }

    func testControlTabMovesBetweenTabs() throws {
        let menu = try XCTUnwrap(viewMenu())

        let next = try XCTUnwrap(item("Show Next Tab", menu))
        XCTAssertEqual(next.keyEquivalent, "\t")
        XCTAssertEqual(next.keyEquivalentModifierMask, [.control])
        XCTAssertEqual(next.action, #selector(BrowserViewController.selectNextTab))

        let previous = try XCTUnwrap(item("Show Previous Tab", menu))
        XCTAssertEqual(previous.keyEquivalent, "\t")
        XCTAssertEqual(previous.keyEquivalentModifierMask, [.control, .shift])
        XCTAssertEqual(previous.action, #selector(BrowserViewController.selectPreviousTab))
    }

    func testTheSignetsMenuAddsAndListsTheSavedPages() throws {
        let menu = AppMainMenu.bookmarksMenu([
            .init(id: 7, title: "Docs", url: "https://docs.test/"),
            .init(id: 9, title: "Home", url: "https://home.test/"),
        ])
        XCTAssertEqual(menu.title, "Signets")

        let add = try XCTUnwrap(item("Ajouter la page courante", menu))
        XCTAssertEqual(add.keyEquivalent, "d")
        XCTAssertEqual(add.keyEquivalentModifierMask, [.command])
        XCTAssertEqual(add.action, #selector(BrowserViewController.addBookmark(_:)))
        XCTAssertNil(add.target, "it travels the responder chain")

        // The saved pages come in store order, each carrying its id.
        let entries = menu.items.filter {
            $0.action == #selector(BrowserViewController.openBookmark(_:))
        }
        XCTAssertEqual(entries.map(\.title), ["Docs", "Home"])
        XCTAssertEqual(entries.map(\.tag), [7, 9])
        XCTAssertEqual(entries.map(\.toolTip), ["https://docs.test/", "https://home.test/"])
        XCTAssertNil(entries.first?.target)

        let remove = try XCTUnwrap(item("Supprimer le signet de la page courante", menu))
        XCTAssertEqual(
            remove.action,
            #selector(BrowserViewController.removeBookmarkForCurrentPage(_:))
        )
        XCTAssertNil(remove.target, "it travels the responder chain")
    }

    func testTheSignetsMenuIsAlwaysPresent() throws {
        let menu = try XCTUnwrap(
            AppMainMenu.build().items.first { $0.title == "Signets" }?.submenu
        )
        // With nothing saved, the two commands are still there.
        XCTAssertNotNil(item("Ajouter la page courante", menu))
        XCTAssertNotNil(item("Supprimer le signet de la page courante", menu))
        XCTAssertTrue(
            menu.items.allSatisfy { $0.action != #selector(BrowserViewController.openBookmark(_:)) },
            "an empty store lists no bookmark entries"
        )
    }

    func testBrowserCommandsTravelTheResponderChain() throws {
        let menu = try XCTUnwrap(fileMenu())
        for item in menu.items where !item.isSeparatorItem {
            XCTAssertNil(item.target, "\(item.title) must travel the responder chain")
        }
    }
}
