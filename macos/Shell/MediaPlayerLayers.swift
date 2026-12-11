// MediaPlayerLayers.swift — the page's video boxes, played by the platform.
//
// A `<video>` is a hole the native player paints (ADR 0066). The engine keeps
// the element and the transport; this file owns one `AVPlayerLayer` per element,
// puts it on the box the engine laid out, and follows the snapshot's playhead.
// The same player is what AirPlay, the Now Playing panel and the media keys
// hang off later, so nothing here paints pixels itself.

import AVFoundation
import AppKit

/// One player per media element, in a layer that clips them to the page.
final class MediaPlayerLayers {
    /// A player and the URL it was built for, so a changed `src` gets a new item.
    private final class Played {
        let layer = AVPlayerLayer()
        var player: AVPlayer
        var url: URL

        init(url: URL) {
            self.url = url
            player = AVPlayer(url: url)
            layer.player = player
            layer.videoGravity = .resize
            layer.backgroundColor = NSColor.black.cgColor
        }

        func replace(url: URL) {
            self.url = url
            player.pause()
            player = AVPlayer(url: url)
            layer.player = player
        }

        /// Follow the engine's transport: its `paused` decides play or pause, and
        /// a playhead that drifted (a seek, a new frame after a stall) is put
        /// back where the page says it is.
        func sync(time: Double, paused: Bool) {
            if paused {
                if player.rate != 0 { player.pause() }
            } else if player.rate == 0 {
                player.play()
            }
            let now = player.currentTime().seconds
            if now.isFinite, abs(now - time) > 0.5 {
                player.seek(
                    to: CMTime(seconds: time, preferredTimescale: 600),
                    toleranceBefore: .zero,
                    toleranceAfter: .zero
                )
            }
        }
    }

    /// The layer the players live in: its bounds are the page's, so a video is
    /// clipped exactly where the page clips.
    let container = CALayer()

    private var played: [UInt32: Played] = [:]

    init() {
        container.masksToBounds = true
        container.backgroundColor = NSColor.clear.cgColor
    }

    /// Put one layer on each ready element's box and drive its transport.
    ///
    /// `bounds` is the view's rect and `engineSize` the frame's size in engine
    /// pixels, so the box scales the way the frame does. The view is unflipped
    /// and engine y grows downwards, so each box is flipped into view space.
    /// Elements this frame no longer reports lose their layer: a page that
    /// removed a video leaves no picture behind.
    func present(_ elements: [MediaElement], in bounds: CGRect, engineSize: CGSize) {
        if ProcessInfo.processInfo.environment["SF_MEDIA_LOG"] != nil {
            for element in elements {
                let line = "media: node=\(element.node) ready=\(element.ready) "
                    + "url=\(element.url) box=\(element.rect) paused=\(element.paused) "
                    + "t=\(element.time) view=\(bounds) engine=\(engineSize)\n"
                FileHandle.standardError.write(Data(line.utf8))
            }
        }
        container.frame = bounds
        guard engineSize.width > 0, engineSize.height > 0 else {
            removeAll()
            return
        }
        let scale = bounds.width / engineSize.width
        var seen: [UInt32] = []
        for element in elements {
            guard element.ready, let url = element.playableURL else { continue }
            seen.append(element.node)
            let entry: Played
            if let existing = played[element.node] {
                if existing.url != url { existing.replace(url: url) }
                entry = existing
            } else {
                entry = Played(url: url)
                container.addSublayer(entry.layer)
                played[element.node] = entry
            }
            let box = MediaGeometry.viewBox(element.rect, in: bounds, scale: scale)
            entry.layer.frame = box
            entry.layer.isHidden = box.isEmpty
            entry.sync(time: element.time, paused: element.paused)
        }
        for node in played.keys where !seen.contains(node) {
            played[node]?.layer.removeFromSuperlayer()
            played[node] = nil
        }
    }

    /// Drop every player. Called when the page goes away: nothing may keep
    /// playing off screen.
    func removeAll() {
        for entry in played.values {
            entry.player.pause()
            entry.layer.removeFromSuperlayer()
        }
        played.removeAll()
    }

    /// Where the layer of `node` sits, or nil when it has none: what a test
    /// reads to check the box, and what a future overlay can ask for.
    func layerFrame(_ node: UInt32) -> CGRect? {
        played[node]?.layer.frame
    }
}
