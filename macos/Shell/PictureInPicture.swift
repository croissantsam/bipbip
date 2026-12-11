// PictureInPicture.swift — the floating window a page asks for.
//
// The engine records `video.requestPictureInPicture()`, names
// `document.pictureInPictureElement` and fires `enterpictureinpicture` and
// `leavepictureinpicture`. The window itself is the platform's, on the same
// `AVPlayerLayer` that paints the element's box (ADR 0068). This file is the
// shell's half: start the window when the snapshot asks for it, stop it when the
// page leaves, and report a close the shell did not ask for back to the engine,
// so the page's own state empties too.

import AVFoundation
import AVKit

/// What `MediaPlayerLayers` needs from a picture-in-picture window: start,
/// stop, and hear that it ended for a reason the shell did not choose. A
/// protocol, so a test can decide without a window server.
protocol PictureInPicturePresenting: AnyObject {
    /// Whether the floating window is on screen now.
    var isActive: Bool { get }
    func start()
    func stop()
    /// Called when the window ended because the user closed it, or because it
    /// failed to open: the page is no longer in picture-in-picture, and the
    /// shell must say so.
    var onEnded: (() -> Void)? { get set }
}

/// The platform window, on the player layer that paints the element.
final class SystemPictureInPicture: NSObject, PictureInPicturePresenting {
    private let controller: AVPictureInPictureController
    var onEnded: (() -> Void)?
    /// Whether the window is closing because the shell asked it to; then the
    /// page already knows and the delegate must stay quiet.
    private var stopping = false

    /// Whether this Mac can show the window at all. A host without the service
    /// makes none, and `MediaPlayerLayers` reports the request as refused
    /// instead of leaving the page in a mode nothing shows.
    static var isSupported: Bool {
        AVPictureInPictureController.isPictureInPictureSupported()
    }

    init?(playerLayer: AVPlayerLayer) {
        guard SystemPictureInPicture.isSupported else { return nil }
        let made: AVPictureInPictureController?
        if #available(macOS 15.0, *) {
            made = AVPictureInPictureController(
                contentSource: .init(playerLayer: playerLayer)
            )
        } else {
            made = AVPictureInPictureController(playerLayer: playerLayer)
        }
        guard let made else { return nil }
        controller = made
        super.init()
        controller.delegate = self
    }

    var isActive: Bool { controller.isPictureInPictureActive }

    /// Ask for the window when the layer is ready for one. Called every frame
    /// while the page keeps its request, so a layer that becomes ready later
    /// still gets its window; once it is active this is a no-op.
    func start() {
        guard !controller.isPictureInPictureActive,
              controller.isPictureInPicturePossible
        else { return }
        stopping = false
        controller.startPictureInPicture()
    }

    /// Take the window down because the page left picture-in-picture.
    func stop() {
        guard controller.isPictureInPictureActive else { return }
        stopping = true
        controller.stopPictureInPicture()
    }
}

extension SystemPictureInPicture: AVPictureInPictureControllerDelegate {
    func pictureInPictureControllerDidStopPictureInPicture(
        _ controller: AVPictureInPictureController
    ) {
        let wasStopping = stopping
        stopping = false
        if !wasStopping { onEnded?() }
    }

    func pictureInPictureController(
        _ controller: AVPictureInPictureController,
        failedToStartPictureInPictureWithError error: Error
    ) {
        // No window opened: the page must not believe it is in one.
        stopping = false
        onEnded?()
    }
}
