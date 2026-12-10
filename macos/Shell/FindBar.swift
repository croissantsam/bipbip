// FindBar.swift — the find bar and the highlight it draws over the page.
//
// The bar owns no search: the engine finds the matches and the browser
// controller keeps the current one. This view only shows a query, a position
// and four buttons, and says what the user asked for through its callbacks.
//
// The highlight is its own thin view over the page: a translucent box on the
// active match only, since drawing every match would hide the page's own text.

import AppKit

/// The bar itself: a search field, the position, and previous/next/close.
final class FindBar: NSView {
    let field = NSSearchField()
    let status = NSTextField(labelWithString: "")
    let previousButton = NSButton(title: "‹", target: nil, action: nil)
    let nextButton = NSButton(title: "›", target: nil, action: nil)
    let closeButton = NSButton(title: "✕", target: nil, action: nil)

    /// The text changed as the user typed.
    var onQuery: ((String) -> Void)?
    /// ⌘G, or the next button.
    var onNext: (() -> Void)?
    /// ⇧⌘G, or the previous button.
    var onPrevious: (() -> Void)?
    /// Escape or the close button.
    var onClose: (() -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
        layer?.cornerRadius = 6
        layer?.borderWidth = 1
        layer?.borderColor = NSColor.separatorColor.cgColor

        field.placeholderString = "Find in page"
        field.target = self
        field.action = #selector(queryChanged)
        // `NSSearchField` sends its action on Return; typing is read from the
        // notification below, so a search runs as the user types, as in a browser.
        field.delegate = self
        field.sendsSearchStringImmediately = true

        status.font = .systemFont(ofSize: 11)
        status.textColor = .secondaryLabelColor
        status.alignment = .center
        status.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        for button in [previousButton, nextButton, closeButton] {
            button.bezelStyle = .inline
            button.controlSize = .small
            button.font = .systemFont(ofSize: 11)
        }
        previousButton.target = self
        previousButton.action = #selector(previousPressed)
        nextButton.target = self
        nextButton.action = #selector(nextPressed)
        closeButton.target = self
        closeButton.action = #selector(closePressed)
        previousButton.toolTip = "Previous Match"
        nextButton.toolTip = "Next Match"
        closeButton.toolTip = "Close Find Bar"
        previousButton.setAccessibilityLabel("Previous Match")
        nextButton.setAccessibilityLabel("Next Match")
        closeButton.setAccessibilityLabel("Close Find Bar")
        status.setAccessibilityLabel("Find result")

        let row = NSStackView(views: [field, status, previousButton, nextButton, closeButton])
        row.orientation = .horizontal
        row.spacing = 6
        row.edgeInsets = NSEdgeInsets(top: 4, left: 8, bottom: 4, right: 4)
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: topAnchor),
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.bottomAnchor.constraint(equalTo: bottomAnchor),
            field.widthAnchor.constraint(greaterThanOrEqualToConstant: 180),
        ])
    }

    required init?(coder: NSCoder) {
        return nil
    }

    /// Whether the bar is on screen; the controller uses it to route ⌘G.
    var isOpen: Bool { superview != nil && !isHidden }

    /// Put the keyboard in the field with its text selected, as ⌘F does.
    func focus() {
        window?.makeFirstResponder(field)
        field.selectText(nil)
    }

    /// Show a result: the position, or that nothing matched.
    func show(_ results: FindResults?) {
        let summary = results?.summary ?? ""
        status.stringValue = summary
        status.textColor = (results?.isEmpty ?? true) && !(results?.query.isEmpty ?? true)
            ? .systemRed
            : .secondaryLabelColor
        let hasMatches = !(results?.isEmpty ?? true)
        previousButton.isEnabled = hasMatches
        nextButton.isEnabled = hasMatches
    }

    @objc private func queryChanged() {
        onQuery?(field.stringValue)
    }

    @objc private func previousPressed() { onPrevious?() }
    @objc private func nextPressed() { onNext?() }
    @objc private func closePressed() { onClose?() }
}

extension FindBar: NSSearchFieldDelegate {
    /// `sendsSearchStringImmediately` is honoured by `controlTextDidChange`, not
    /// by the action alone: Return is rare on a find field.
    func controlTextDidChange(_ notification: Notification) {
        guard (notification.object as? NSSearchField) === field else { return }
        onQuery?(field.stringValue)
    }
}

/// A translucent box over the active match. It takes no input (the page keeps
/// the mouse and the keyboard) and draws nothing when there is no match.
final class FindHighlightView: NSView {
    /// The current match's rectangle, in this view's coordinates; nil draws
    /// nothing. The other matches are left unmarked: a page covered in boxes is
    /// harder to read than one with the place marked.
    var highlight: CGRect? {
        didSet { needsDisplay = true }
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
    }

    required init?(coder: NSCoder) {
        return nil
    }

    override var isFlipped: Bool { false }

    /// The page keeps the pointer: the highlight is a decoration, not a target.
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func draw(_ dirtyRect: NSRect) {
        guard let highlight else { return }
        let path = NSBezierPath(roundedRect: highlight, xRadius: 2, yRadius: 2)
        NSColor.systemYellow.withAlphaComponent(0.35).setFill()
        path.fill()
        NSColor.systemOrange.withAlphaComponent(0.8).setStroke()
        path.lineWidth = 1
        path.stroke()
    }
}
