// DownloadsSheet.swift — the files this session saved, and how far each one got.
//
// The engine reports bytes, not a total, so a row shows the bytes that arrived
// and the word "downloading"; a percentage would be invented. A failure is shown
// as a failure: a page that needs a session answers with its sign-in page, and
// saving that as the file would be a lie the sheet must not tell.

import AppKit

final class DownloadsSheet: NSViewController, NSTableViewDataSource, NSTableViewDelegate {
    private let table = NSTableView()
    private let scroll = NSScrollView()
    private let emptyLabel = NSTextField(labelWithString: "No downloads yet.")
    private let closeButton = NSButton(title: "Done", target: nil, action: nil)

    private(set) var items: [DownloadItem] = []

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 560, height: 320))

        table.addTableColumn(NSTableColumn(identifier: .init("row")))
        table.headerView = nil
        table.rowHeight = 40
        table.dataSource = self
        table.delegate = self

        scroll.documentView = table
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder

        emptyLabel.textColor = .secondaryLabelColor
        emptyLabel.alignment = .center

        closeButton.target = self
        closeButton.action = #selector(closePressed)
        closeButton.keyEquivalent = "\r"

        for view in [scroll, emptyLabel, closeButton] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            root.addSubview(view)
        }
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            scroll.bottomAnchor.constraint(equalTo: closeButton.topAnchor, constant: -8),

            emptyLabel.centerXAnchor.constraint(equalTo: scroll.centerXAnchor),
            emptyLabel.centerYAnchor.constraint(equalTo: scroll.centerYAnchor),

            closeButton.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            closeButton.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
        ])
        view = root
    }

    /// Show this session's downloads, newest last.
    func show(items: [DownloadItem]) {
        self.items = items
        emptyLabel.isHidden = !items.isEmpty
        table.reloadData()
    }

    /// Redraw one row after its state changed; an unknown id is ignored, since a
    /// download can finish after the sheet was rebuilt.
    func update(_ item: DownloadItem) {
        guard let index = items.firstIndex(where: { $0.id == item.id }) else { return }
        items[index] = item
        table.reloadData(forRowIndexes: IndexSet(integer: index), columnIndexes: IndexSet(integer: 0))
    }

    private func present(_ item: DownloadItem) -> NSView {
        let title = NSTextField(labelWithString: item.filename)
        title.font = .systemFont(ofSize: 13)
        title.lineBreakMode = .byTruncatingTail
        let detail = NSTextField(labelWithString: item.summary)
        detail.font = .systemFont(ofSize: 11)
        detail.textColor = item.isRunning ? .secondaryLabelColor : .labelColor
        detail.lineBreakMode = .byTruncatingMiddle
        let stack = NSStackView(views: [title, detail])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 2
        return stack
    }

    func numberOfRows(in tableView: NSTableView) -> Int { items.count }

    func tableView(
        _ tableView: NSTableView,
        viewFor tableColumn: NSTableColumn?,
        row: Int
    ) -> NSView? {
        guard items.indices.contains(row) else { return nil }
        return present(items[row])
    }

    @objc private func closePressed() {
        dismiss(nil)
    }
}
