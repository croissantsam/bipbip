// LoadOverlayView.swift — the surface shown while a load runs, and when it
// fails.
//
// It owns no engine state: the controller sets `mode` and the view lays itself
// out for it. The loading state is transparent, so the previous page stays
// visible under the spinner; the failure state is not, so a stale frame cannot
// be mistaken for the new page.

import AppKit

final class LoadOverlayView: NSView {
    enum Mode: Equatable {
        case loading(String)
        /// A failure, and whether it is worth offering a retry for.
        case failure(String, canRetry: Bool)
    }

    /// What the surface is showing. Setting it is the whole API.
    var mode: Mode? {
        didSet { applyMode() }
    }

    /// Called when the user presses "Try Again".
    var onRetry: (() -> Void)?

    /// The retry affordance, so a test can press it the way a user does.
    private(set) var retryButton = NSButton(title: "Try Again", target: nil, action: nil)
    private let spinner = NSProgressIndicator()
    private let message = NSTextField(labelWithString: "")
    private let stack = NSStackView()

    convenience init() {
        self.init(frame: .zero)
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        build()
        applyMode()
    }

    required init?(coder: NSCoder) {
        return nil
    }

    var isShowing: Bool { !isHidden }

    private func applyMode() {
        var loading = false
        var failed = false
        retryButton.isHidden = true
        switch mode {
        case .loading(let text):
            message.stringValue = text
            loading = true
        case .failure(let text, let canRetry):
            message.stringValue = text
            failed = true
            retryButton.isHidden = !canRetry
        case nil:
            break
        }
        if loading {
            spinner.startAnimation(nil)
        } else {
            spinner.stopAnimation(nil)
        }
        spinner.isHidden = !loading
        // A failure hides the stale frame; a load leaves the page visible.
        layer?.backgroundColor = failed
            ? NSColor.windowBackgroundColor.withAlphaComponent(0.94).cgColor
            : nil
        isHidden = mode == nil
    }

    private func build() {
        wantsLayer = true

        spinner.style = .spinning
        spinner.controlSize = .regular
        spinner.translatesAutoresizingMaskIntoConstraints = false

        message.font = .systemFont(ofSize: 13)
        message.textColor = .secondaryLabelColor
        message.alignment = .center
        message.maximumNumberOfLines = 4
        message.lineBreakMode = .byWordWrapping
        message.preferredMaxLayoutWidth = 420
        message.translatesAutoresizingMaskIntoConstraints = false

        retryButton.target = self
        retryButton.action = #selector(retry(_:))
        retryButton.bezelStyle = .rounded
        retryButton.translatesAutoresizingMaskIntoConstraints = false

        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        stack.addArrangedSubview(spinner)
        stack.addArrangedSubview(message)
        stack.addArrangedSubview(retryButton)

        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, constant: -40),
            message.widthAnchor.constraint(lessThanOrEqualToConstant: 460),
        ])
    }

    @objc private func retry(_ sender: Any?) {
        onRetry?()
    }
}
