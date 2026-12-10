// HistorySheet.swift — the history list, shown as a sheet over the window.
//
// The sheet decides nothing: `HistoryList` orders and filters the rows, and the
// controller owns the store. This view shows what it is given and says which
// address the user picked, so opening an entry is the same navigation as typing
// it.
//
// A sheet is used rather than a second window (one window controller, ADR-free
// house rule): the browser has one controller, and every extra surface attaches
// to it.

import AppKit

final class HistorySheet: NSViewController, NSTableViewDataSource, NSTableViewDelegate {
    /// A row was chosen: load this address in the active tab.
    var onOpen: ((String) -> Void)?
    /// The user asked to forget every visit.
    var onClear: (() -> Void)?

    private let search = NSSearchField()
    private let table = NSTableView()
    private let scroll = NSScrollView()
    private let emptyLabel = NSTextField(labelWithString: "Nothing visited yet.")
    private let clearButton = NSButton(title: "Clear History", target: nil, action: nil)
    private let closeButton = NSButton(title: "Done", target: nil, action: nil)

    /// Everything the store holds; the search filters it.
    private var entries: [HistoryEntry] = []
    /// What the table shows, in display order.
    private(set) var rows: [HistoryRow] = []

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 560, height: 420))

        search.placeholderString = "Search history"
        search.target = self
        search.action = #selector(searchChanged)
        search.delegate = self
        search.sendsSearchStringImmediately = true

        table.addTableColumn(NSTableColumn(identifier: .init("row")))
        table.headerView = nil
        table.rowHeight = 40
        table.dataSource = self
        table.delegate = self
        table.target = self
        table.doubleAction = #selector(openSelected)

        scroll.documentView = table
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder

        emptyLabel.textColor = .secondaryLabelColor
        emptyLabel.alignment = .center

        clearButton.target = self
        clearButton.action = #selector(clearPressed)
        closeButton.target = self
        closeButton.action = #selector(closePressed)
        closeButton.keyEquivalent = "\r"

        for view in [search, scroll, emptyLabel, clearButton, closeButton] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            root.addSubview(view)
        }
        NSLayoutConstraint.activate([
            search.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            search.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            search.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),

            scroll.topAnchor.constraint(equalTo: search.bottomAnchor, constant: 8),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            scroll.bottomAnchor.constraint(equalTo: clearButton.topAnchor, constant: -8),

            emptyLabel.centerXAnchor.constraint(equalTo: scroll.centerXAnchor),
            emptyLabel.centerYAnchor.constraint(equalTo: scroll.centerYAnchor),

            clearButton.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            clearButton.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),

            closeButton.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            closeButton.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
        ])
        view = root
    }

    /// Show this history: newest first, filtered by the field's own query.
    func show(entries: [HistoryEntry]) {
        self.entries = entries
        applyFilter()
    }

    private func applyFilter() {
        rows = HistoryList.rows(from: entries, matching: search.stringValue)
        emptyLabel.isHidden = !rows.isEmpty
        table.reloadData()
    }

    /// Load the address of the selected row, if there is one.
    func openSelectedRow() {
        let index = table.selectedRow
        guard rows.indices.contains(index) else { return }
        onOpen?(rows[index].url)
    }

    private func present(_ row: HistoryRow) -> NSView {
        let title = NSTextField(labelWithString: row.title)
        title.font = .systemFont(ofSize: 13)
        title.lineBreakMode = .byTruncatingTail
        let detail = NSTextField(labelWithString: "\(row.summary)  ·  \(row.url)")
        detail.font = .systemFont(ofSize: 11)
        detail.textColor = .secondaryLabelColor
        detail.lineBreakMode = .byTruncatingMiddle
        let stack = NSStackView(views: [title, detail])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 2
        return stack
    }

    // MARK: - Table

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

    func tableView(
        _ tableView: NSTableView,
        viewFor tableColumn: NSTableColumn?,
        row: Int
    ) -> NSView? {
        guard rows.indices.contains(row) else { return nil }
        return present(rows[row])
    }

    // MARK: - Actions

    @objc private func searchChanged() { applyFilter() }

    @objc private func openSelected() { openSelectedRow() }

    @objc private func clearPressed() {
        onClear?()
        applyFilter()
    }

    @objc private func closePressed() {
        dismiss(nil)
    }
}

extension HistorySheet: NSSearchFieldDelegate {
    func controlTextDidChange(_ notification: Notification) {
        guard (notification.object as? NSSearchField) === search else { return }
        applyFilter()
    }
}
