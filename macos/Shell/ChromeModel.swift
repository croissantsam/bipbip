// ChromeModel.swift — what the SwiftUI chrome draws, and nothing else.
//
// The chrome is a view of the browser's state, so the state lives here: the tab
// strip's labels, the address field's text, the status line, the load overlay,
// the find bar, the sheets. `BrowserViewController` owns the engine and writes
// into this model; the SwiftUI views read it and call the controller back
// through the commands. No engine call happens here, so the model is cheap to
// publish and a view update never waits for the engine (ADR 0059).

import Combine
import Foundation

/// One tab as the strip draws it. `id` is the `ShellTab`'s own identity, so a
/// closing ahead of a tab cannot make a row point at its neighbour.
struct ChromeTab: Identifiable, Equatable {
    let id: UUID
    let label: String
    /// Whether this is the tab on screen.
    let isActive: Bool
}

/// The state behind the loading and failure surface.
///
/// It is one object so the controller keeps writing `overlay.mode = …` exactly
/// as it did for the AppKit view: the difference is that the mode now lives in
/// the model the SwiftUI overlay observes.
@MainActor
final class ChromeOverlay {
    /// What the surface is showing, or nil when the page has the screen.
    enum Mode: Equatable {
        case loading(String)
        /// A failure, and whether it is worth offering a retry for.
        case failure(String, canRetry: Bool)
    }

    private weak var model: ChromeModel?

    /// Called when the user presses "Try Again".
    var onRetry: (() -> Void)?

    init(model: ChromeModel) {
        self.model = model
    }

    var mode: Mode? {
        get { model?.overlayMode }
        set { model?.overlayMode = newValue }
    }

    /// Whether the surface covers the page.
    var isShowing: Bool { mode != nil }

    /// Whether the failure offers a button the user can press.
    var canRetry: Bool {
        if case .failure(_, true)? = mode { return true }
        return false
    }

    /// Press "Try Again". The button in the SwiftUI overlay calls this, and so
    /// does a test.
    func retry() {
        guard canRetry else { return }
        onRetry?()
    }
}

/// Which sheet is over the window, if any.
enum ChromeSheet: String, Identifiable {
    case history
    case downloads

    var id: String { rawValue }
}

/// Everything the chrome shows. One object, so a frame or a load that changes
/// two parts of the chrome publishes them together.
@MainActor
final class ChromeModel: ObservableObject {
    /// The tab strip, in strip order.
    @Published var tabs: [ChromeTab] = []
    /// The tab on screen, so the strip can scroll it into view.
    @Published var activeTabID: UUID?
    /// What the address field holds. While `addressEditing` is true this is the
    /// user's text, and a load that ends must not overwrite it (ADR 0041).
    @Published var addressDraft = ""
    /// Whether the keyboard is in the address field.
    @Published var addressEditing = false
    /// Bumped to ask the view to put the keyboard in the address field (⌘L).
    @Published var addressFocusRequest = 0
    /// The status line: page state, or the address under the pointer.
    @Published var status = "Ready"
    /// Whether the page on screen has somewhere to go each way.
    @Published var canGoBack = false
    @Published var canGoForward = false
    /// The loading or failure surface; nil leaves the page visible.
    @Published var overlayMode: ChromeOverlay.Mode?
    /// Whether the find bar is over the page.
    @Published var findOpen = false
    /// What the user typed in the find field.
    @Published var findQuery = ""
    /// "1 of 3", "No matches", or empty when nothing is searched.
    @Published var findSummary = ""
    /// Whether the query matched anything, so ‹ and › can be disabled.
    @Published var findHasMatches = false
    /// Bumped to ask the view to put the keyboard in the find field (⌘F).
    @Published var findFocusRequest = 0
    /// The active match's box, already flipped into the SwiftUI page area's own
    /// coordinates (y from the top); nil draws nothing.
    @Published var findHighlight: CGRect?
    /// The sheet over the window, if any.
    @Published var sheet: ChromeSheet?
    /// Every visit the history sheet can show, and the rows its filter leaves.
    @Published var historyEntries: [HistoryEntry] = []
    @Published var historyRows: [HistoryRow] = []
    @Published var historyQuery = ""
    /// The downloads this session started, newest last.
    @Published var downloads: [DownloadItem] = []

    /// The page surface the SwiftUI page area hosts. Owned by the controller,
    /// which is also the only thing that draws into it.
    weak var surface: PageSurfaceView?
    /// The controller the chrome sends its commands to. Weak, so the view graph
    /// cannot keep the window's controller alive.
    weak var controller: BrowserViewController?

    /// The loading and failure surface, written exactly as the AppKit view was.
    lazy var overlay = ChromeOverlay(model: self)
}
