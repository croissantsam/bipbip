// ShellTab.swift — one tab: its own page, and what the chrome calls it.
//
// A tab owns its page, so switching tabs changes which page the surface shows;
// the engine keeps each page's layout, scroll and pixels. The address and title
// belong to the tab too: they are what the tab strip and the window show when
// it is active.

import Foundation

/// Why a tab's last load failed, and how to re-issue it (nil when it cannot
/// be, such as a history step with nowhere to go).
struct LoadFailure {
    let message: String
    let retry: (() -> Void)?
}

final class ShellTab {
    /// The tab's identity. The chrome names a tab by this, not by its position,
    /// so a closing ahead of it cannot make a click land on its neighbour.
    let id = UUID()
    let page: Page
    /// The URL the tab's address bar shows (the last one it was told).
    var url: String
    /// The document's title, as last read from the engine.
    var title = ""
    /// Why the tab's last load failed, and how to retry it; nil after a load
    /// that succeeded. It lives here, not in the overlay, so a failure stays
    /// with the tab that hit it.
    var failure: LoadFailure?

    init(page: Page, url: String) {
        self.page = page
        self.url = url
    }

    /// What the window is called when this tab is active.
    var caption: String { WindowTitle.forDocument(title: title, url: url) }

    /// What the tab strip shows for this tab.
    var stripLabel: String { WindowTitle.tabLabel(title: title, url: url) }
}
