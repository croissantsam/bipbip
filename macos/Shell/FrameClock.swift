// FrameClock.swift — one display link per window (ADR 0055 D1).
//
// The shell used to run a 60 Hz `Timer` that guessed the display's rate and asked
// the page whether it had an animation. A timer cannot answer a 120 Hz screen, it
// fires while the window is covered, and it queues another tick behind a frame
// that took 35 ms. The display link answers the display's real period, and the
// page says whether a frame is worth its cost.

import CoreVideo
import Foundation
import QuartzCore

/// One frame clock per window (ADR 0055 D1).
///
/// The link is the window's, not the page's: a 120 Hz screen gives 120 chances a
/// second and a 60 Hz one gives 60, and the rate is never hard-coded. Two rules
/// keep the main thread free:
///
/// - a page with nothing due is not drawn: the link asks, gets `false`, and does
///   no work;
/// - a tick that arrives while a frame runs is dropped, not queued: two frames
///   for one display refresh would paint the same pixels twice.
/// `@unchecked Sendable`: the link's thread touches one lock-guarded flag and
/// nothing else, and every other member is read and written on the main thread.
final class FrameClock: @unchecked Sendable {
    /// Whether the page wants a frame at this host time, in milliseconds.
    var pageIsDue: (Double) -> Bool = { _ in false }
    /// Draw one frame. Runs on the main thread, once per refresh at most.
    var drawFrame: (Double) -> Void = { _ in }
    /// Whether the window is covered, hidden or minimised.
    var isOffScreen: () -> Bool = { false }

    /// Ticks the clock refused because a frame was running, or because the last
    /// frame cost more than the display period.
    private(set) var droppedTicks = 0
    /// Frames drawn (the tests and the smoke report read this).
    private(set) var framesDrawn = 0
    /// Refreshes the link delivered, before coalescing. A running link ticks
    /// even when no page wants a frame, so this is how a dead link is told from
    /// an idle page.
    private(set) var ticks = 0
    /// Why the link is not running, in words. A link that fails leaves every
    /// animation on the window frozen with no other symptom, so the shell shows
    /// this on its status line.
    private(set) var startError: String?

    /// Whether a display link is running.
    var isRunning: Bool { link != nil }

    /// How the link is created. Injected so a test can make it fail: the real
    /// creator only fails on a machine with no active display.
    typealias LinkCreator = (inout CVDisplayLink?) -> CVReturn

    private var link: CVDisplayLink?
    private var frameRunning = false
    /// Before this host time, no frame is drawn: the display period after a slow
    /// frame is time the clock gives back.
    private var nextTickAtMs = 0.0
    private var lastAllowedTickMs = 0.0
    private let tickLock = NSLock()
    private var tickQueued = false

    deinit {
        stop()
    }

    /// Start asking the display for ticks. Safe to call twice: the second call
    /// does nothing, so a reload does not stack two links on one window.
    ///
    /// Answers whether the link runs. A failure is never silent: it is kept in
    /// [`startError`](Self::startError) for the caller to show.
    @discardableResult
    func start(createLink: LinkCreator = { CVDisplayLinkCreateWithActiveCGDisplays(&$0) }) -> Bool {
        guard link == nil else { return true }
        var created: CVDisplayLink?
        let createdCode = createLink(&created)
        guard createdCode == kCVReturnSuccess, let created else {
            startError = "no display link (CVReturn \(createdCode))"
            return false
        }
        let context = Unmanaged.passUnretained(self).toOpaque()
        let callbackCode = CVDisplayLinkSetOutputCallback(created, { _, _, _, _, _, context in
            guard let context else { return kCVReturnSuccess }
            Unmanaged<FrameClock>.fromOpaque(context).takeUnretainedValue().displayLinkFired()
            return kCVReturnSuccess
        }, context)
        guard callbackCode == kCVReturnSuccess else {
            startError = "the display link took no callback (CVReturn \(callbackCode))"
            return false
        }
        let startCode = CVDisplayLinkStart(created)
        guard startCode == kCVReturnSuccess else {
            startError = "the display link did not start (CVReturn \(startCode))"
            return false
        }
        startError = nil
        link = created
        return true
    }

    func stop() {
        if let link {
            CVDisplayLinkStop(link)
        }
        link = nil
    }

    /// A display refresh, on the link's own thread.
    ///
    /// One hop to the main thread is enough: the ticks that arrive while the hop
    /// waits are the same refresh, and the next refresh replaces them.
    private func displayLinkFired() {
        tickLock.lock()
        if tickQueued {
            tickLock.unlock()
            return
        }
        tickQueued = true
        tickLock.unlock()
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.tickLock.lock()
            self.tickQueued = false
            self.tickLock.unlock()
            self.tick()
        }
    }

    /// One display refresh, on the main thread.
    ///
    /// The link calls this, and so do the tests, which is why it is not private.
    func tick() {
        ticks += 1
        let now = CACurrentMediaTime() * 1000
        guard !frameRunning else {
            // A refresh during a frame means the pixels are already being made:
            // a second frame for this refresh is the same picture twice.
            droppedTicks += 1
            return
        }
        if now < nextTickAtMs {
            droppedTicks += 1
            return
        }
        // Off screen: one pass a second, so a covered page's timers still fire
        // without costing a frame per refresh.
        if isOffScreen() && now - lastAllowedTickMs < 1000 {
            return
        }
        lastAllowedTickMs = now
        guard pageIsDue(now) else { return }
        frameRunning = true
        drawFrame(now)
        frameRunning = false
        framesDrawn += 1
        // A frame slower than the display period must not be followed by the
        // backlog it swallowed: give the time back, as the old adaptive timer did.
        let spent = CACurrentMediaTime() * 1000 - now
        nextTickAtMs = now + min(spent * 1.5, 100.0)
    }
}
