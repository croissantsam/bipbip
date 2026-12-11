// ChromeView.swift — the shell's chrome, in SwiftUI.
//
// The chrome draws what `ChromeModel` holds and calls the controller for every
// command; it owns no browser state of its own. The page itself is not SwiftUI:
// `PageSurfaceView` is the AppKit view that draws the engine's pixels and takes
// the pointer and the keyboard, so it is hosted through `NSViewRepresentable`.
// Everything around it — tabs, toolbar, status line, overlay, find bar and
// sheets — is SwiftUI.

import AppKit
import SwiftUI

// MARK: - The whole chrome

@MainActor
struct ChromeView: View {
    @ObservedObject var model: ChromeModel

    var body: some View {
        VStack(spacing: 0) {
            TabStripView(model: model)
            ToolbarView(model: model)
            StatusLineView(text: model.status)
            PageAreaView(model: model)
        }
        .sheet(item: $model.sheet) { sheet in
            switch sheet {
            case .history:
                HistorySheetView(model: model)
                    .frame(width: 560, height: 420)
            case .downloads:
                DownloadsSheetView(model: model)
                    .frame(width: 560, height: 320)
            }
        }
    }
}

// MARK: - Tab strip

@MainActor
struct TabStripView: View {
    @ObservedObject var model: ChromeModel

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(Array(model.tabs.enumerated()), id: \.element.id) { index, tab in
                        TabItemView(model: model, tab: tab, index: index)
                            .id(tab.id)
                    }
                    Button {
                        model.controller?.newTab()
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 10, weight: .bold))
                            .frame(width: 22, height: 22)
                    }
                    .buttonStyle(.borderless)
                    .help("New Tab")
                    .accessibilityLabel("New Tab")
                    .accessibilityIdentifier("new-tab")
                }
                .padding(.horizontal, 12)
            }
            // A tab opened past the right edge is scrolled into view; the strip
            // keeps the active tab visible the way an AppKit one did.
            .onChange(of: model.activeTabID) { _, id in
                guard let id else { return }
                withAnimation(.easeInOut(duration: 0.15)) {
                    proxy.scrollTo(id, anchor: .center)
                }
            }
        }
        .frame(height: 44)
    }
}

/// One tab: the title that selects it and the × that closes it.
@MainActor
struct TabItemView: View {
    @ObservedObject var model: ChromeModel
    let tab: ChromeTab
    let index: Int

    var body: some View {
        HStack(spacing: 0) {
            Button {
                model.controller?.selectTab(id: tab.id)
            } label: {
                Text(tab.label)
                    .font(.system(size: 11))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: 180, alignment: .leading)
                    .padding(.vertical, 5)
                    .padding(.leading, 8)
                    .padding(.trailing, 6)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("tab-\(index)")

            Button {
                model.controller?.requestCloseTab(id: tab.id)
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 8, weight: .semibold))
                    .padding(4)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Close Tab")
            .accessibilityLabel("Close Tab")
            .accessibilityIdentifier("close-tab-\(index)")
            .padding(.trailing, 4)
        }
        .background(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(tab.isActive ? Color.accentColor.opacity(0.22) : Color.secondary.opacity(0.10))
        )
        // SwiftUI has no gesture for the middle button, so the row carries the
        // AppKit view that claims it. A left click falls through to the buttons.
        .overlay(MiddleClickClose(model: model, tabID: tab.id))
    }
}

/// The middle-click target of one tab row.
///
/// It claims only mouse button 2: every other event is passed through, so the
/// tab's own button still selects it and the menu system still gets the right
/// button. A middle click closes the tab the row belongs to, as every other
/// browser does.
@MainActor
final class TabMiddleClickView: NSView {
    weak var model: ChromeModel?
    var tabID: UUID?

    /// Whether an event of this type and button is the row's. Button 2 is the
    /// middle one (0 is the left, 1 the right), the same numbering the page's
    /// own middle-click recognizer uses.
    static func claims(buttonNumber: Int, type: NSEvent.EventType) -> Bool {
        guard buttonNumber == 2 else { return false }
        switch type {
        case .otherMouseDown, .otherMouseUp, .otherMouseDragged:
            return true
        default:
            return false
        }
    }

    /// The event being dispatched decides, so a click that is not a middle click
    /// belongs to whatever is under this view. No current event means nothing is
    /// being dispatched, so nothing is claimed either.
    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let event = NSApp.currentEvent,
              Self.claims(buttonNumber: event.buttonNumber, type: event.type)
        else { return nil }
        return super.hitTest(point)
    }

    override func otherMouseUp(with event: NSEvent) {
        guard let model, let tabID else { return }
        model.controller?.requestCloseTab(id: tabID)
    }
}

/// Hosts the row's middle-click target over the SwiftUI row.
@MainActor
struct MiddleClickClose: NSViewRepresentable {
    let model: ChromeModel
    let tabID: UUID

    func makeNSView(context: Context) -> TabMiddleClickView {
        let view = TabMiddleClickView()
        view.model = model
        view.tabID = tabID
        return view
    }

    func updateNSView(_ view: TabMiddleClickView, context: Context) {
        view.model = model
        view.tabID = tabID
    }
}

// MARK: - Toolbar and status line

@MainActor
struct ToolbarView: View {
    @ObservedObject var model: ChromeModel
    @FocusState private var addressFocused: Bool

    var body: some View {
        HStack(spacing: 8) {
            Button { model.controller?.backPressed() } label: {
                Image(systemName: "chevron.backward")
            }
            .disabled(!model.canGoBack)
            .help("Back")
            .accessibilityLabel("Back")

            Button { model.controller?.forwardPressed() } label: {
                Image(systemName: "chevron.forward")
            }
            .disabled(!model.canGoForward)
            .help("Forward")
            .accessibilityLabel("Forward")

            Button { model.controller?.reloadPressed() } label: {
                Image(systemName: "arrow.clockwise")
            }
            .help("Reload Page")
            .accessibilityLabel("Reload Page")

            TextField("Search or enter address", text: $model.addressDraft)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12))
                .focused($addressFocused)
                .onSubmit { model.controller?.submitAddress() }
                .onChange(of: addressFocused) { _, focused in
                    model.controller?.addressEditingChanged(focused)
                }
                .accessibilityIdentifier("address-bar")

            Button("Go") { model.controller?.submitAddress() }
                .accessibilityIdentifier("go")
        }
        .buttonStyle(.bordered)
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.bottom, 6)
        // ⌘L asks for the keyboard; the counter changes even when the field
        // already held it, so every press focuses the bar again.
        .onChange(of: model.addressFocusRequest) { _, _ in
            addressFocused = true
        }
        .onAppear {
            // A request made before the view existed (⌘L right after launch).
            if model.addressEditing { addressFocused = true }
        }
    }
}

@MainActor
struct StatusLineView: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 12)
            .padding(.bottom, 4)
            .accessibilityLabel("Status")
    }
}

// MARK: - The page, and what sits over it

@MainActor
struct PageAreaView: View {
    @ObservedObject var model: ChromeModel

    var body: some View {
        ZStack(alignment: .topTrailing) {
            PageSurfaceRepresentable(surface: model.surface)
                .background(Color(nsColor: .textBackgroundColor))

            if let mode = model.overlayMode {
                OverlayView(model: model, mode: mode)
            }

            if let rect = model.findHighlight {
                RoundedRectangle(cornerRadius: 2)
                    .fill(Color.yellow.opacity(0.35))
                    .overlay(
                        RoundedRectangle(cornerRadius: 2)
                            .stroke(Color.orange.opacity(0.8), lineWidth: 1)
                    )
                    .frame(width: rect.width, height: rect.height)
                    .position(x: rect.midX, y: rect.midY)
                    .allowsHitTesting(false)
            }

            if model.findOpen {
                FindBarView(model: model)
                    .padding(8)
            }
        }
    }
}

/// The AppKit page surface, hosted. The controller owns the instance: this view
/// only puts it in the SwiftUI layout, so the engine's pixels, the pointer and
/// the keyboard are unchanged.
@MainActor
struct PageSurfaceRepresentable: NSViewRepresentable {
    let surface: PageSurfaceView?

    func makeNSView(context: Context) -> PageSurfaceView {
        let view = surface ?? PageSurfaceView(frame: .zero)
        view.translatesAutoresizingMaskIntoConstraints = true
        view.autoresizingMask = [.width, .height]
        return view
    }

    func updateNSView(_ nsView: PageSurfaceView, context: Context) {}
}

/// The spinner over a load, and the message and retry the failure offers.
@MainActor
struct OverlayView: View {
    @ObservedObject var model: ChromeModel
    let mode: ChromeOverlay.Mode

    private var message: String {
        switch mode {
        case .loading(let text), .failure(let text, _):
            return text
        }
    }

    private var canRetry: Bool {
        if case .failure(_, true) = mode { return true }
        return false
    }

    var body: some View {
        ZStack {
            // A failure hides the stale frame; a load leaves the page visible.
            if case .failure = mode {
                Color(nsColor: .windowBackgroundColor).opacity(0.94)
            }
            VStack(spacing: 12) {
                if case .loading = mode {
                    ProgressView()
                        .controlSize(.regular)
                }
                Text(message)
                    .font(.system(size: 13))
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 460)
                if canRetry {
                    Button("Try Again") { model.overlay.retry() }
                        .buttonStyle(.bordered)
                        .accessibilityIdentifier("retry")
                }
            }
            .padding(20)
        }
        // The spinner never takes the pointer: a wheel turned during a load is
        // queued by the controller and must reach the page under it. A failure
        // does take it, so the page behind it cannot be clicked.
        .allowsHitTesting(canRetry)
    }
}

/// The find bar: a query, the position, and previous/next/close.
@MainActor
struct FindBarView: View {
    @ObservedObject var model: ChromeModel
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11))
                .foregroundStyle(.secondary)

            TextField("Find in page", text: $model.findQuery)
                .textFieldStyle(.plain)
                .font(.system(size: 12))
                .frame(minWidth: 180)
                .focused($focused)
                .onSubmit { model.controller?.findNext() }
                .onChange(of: model.findQuery) { _, query in
                    model.controller?.runFind(query)
                }
                .accessibilityIdentifier("find-field")

            Text(model.findSummary)
                .font(.system(size: 11))
                .foregroundStyle(
                    model.findHasMatches || model.findQuery.isEmpty
                        ? Color.secondary
                        : Color.red
                )
                .accessibilityLabel("Find result")

            Button("‹") { model.controller?.findPrevious() }
                .disabled(!model.findHasMatches)
                .help("Previous Match")
                .accessibilityLabel("Previous Match")
            Button("›") { model.controller?.findNext() }
                .disabled(!model.findHasMatches)
                .help("Next Match")
                .accessibilityLabel("Next Match")
            Button("✕") { model.controller?.hideFindBar() }
                .help("Close Find Bar")
                .accessibilityLabel("Close Find Bar")
        }
        .buttonStyle(.borderless)
        .padding(.leading, 8)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .frame(width: 440, height: 32)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(Color(nsColor: .windowBackgroundColor))
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .stroke(Color(nsColor: .separatorColor), lineWidth: 1)
                )
        )
        .onAppear { focused = true }
        .onChange(of: model.findFocusRequest) { _, _ in focused = true }
    }
}

// MARK: - Sheets

@MainActor
struct HistorySheetView: View {
    @ObservedObject var model: ChromeModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField("Search history", text: $model.historyQuery)
                .textFieldStyle(.roundedBorder)
                .onChange(of: model.historyQuery) { _, _ in
                    model.controller?.applyHistoryFilter()
                }

            ZStack {
                List(model.historyRows, id: \.url) { row in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.title)
                            .font(.system(size: 13))
                            .lineLimit(1)
                        Text("\(row.summary)  ·  \(row.url)")
                            .font(.system(size: 11))
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    .contentShape(Rectangle())
                    .onTapGesture(count: 2) {
                        model.controller?.openHistoryEntry(row.url)
                    }
                }
                if model.historyRows.isEmpty {
                    Text("Nothing visited yet.")
                        .foregroundStyle(.secondary)
                }
            }
            .border(Color(nsColor: .separatorColor))

            HStack {
                Button("Clear History") { model.controller?.clearHistory() }
                Spacer()
                Button("Done") { model.controller?.closeSheet() }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(12)
    }
}

@MainActor
struct DownloadsSheetView: View {
    @ObservedObject var model: ChromeModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ZStack {
                List(model.downloads) { item in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.filename)
                            .font(.system(size: 13))
                            .lineLimit(1)
                        Text(item.summary)
                            .font(.system(size: 11))
                            .foregroundStyle(item.isRunning ? Color.secondary : Color.primary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                }
                if model.downloads.isEmpty {
                    Text("No downloads yet.")
                        .foregroundStyle(.secondary)
                }
            }
            .border(Color(nsColor: .separatorColor))

            HStack {
                Spacer()
                Button("Done") { model.controller?.closeSheet() }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(12)
    }
}
