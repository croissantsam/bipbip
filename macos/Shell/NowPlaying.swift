// NowPlaying.swift — the Mac's own controls, on the page's player.
//
// ADR 0066 gives the picture to the platform player, and the platform's
// services come with it: the Now Playing panel, the keyboard's play/pause keys,
// Control Center and AirPlay. This file is the bridge between those services
// and the element the engine owns: a command moves the player *and* tells the
// engine, so `paused`, `currentTime` and the page's events stay right.

import AVFoundation
import MediaPlayer

/// The Now Playing panel and the remote commands, for the page's player.
final class NowPlayingController {
    /// What a remote command asks for. `MediaPlayerLayers` answers it on the
    /// player and forwards it to the engine.
    var onCommand: ((String, Double) -> Void)?

    /// The title the panel shows, kept from the last frame.
    private var title = ""

    init() {
        let center = MPRemoteCommandCenter.shared()
        // The Mac's play/pause keys, Control Center and the AirPlay panel all
        // arrive here, one command at a time.
        center.playCommand.addTarget { [weak self] _ in
            self?.handleRemote("play", 0)
            return .success
        }
        center.pauseCommand.addTarget { [weak self] _ in
            self?.handleRemote("pause", 0)
            return .success
        }
        center.togglePlayPauseCommand.addTarget { [weak self] _ in
            self?.handleRemote("toggle", 0)
            return .success
        }
        center.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let event = event as? MPChangePlaybackPositionCommandEvent else {
                return .commandFailed
            }
            self?.handleRemote("seek", event.positionTime)
            return .success
        }
        // A page cannot skip tracks: those commands stay disabled rather than
        // answering a key that would do nothing.
    }

    /// One command from the panel or the keyboard, as the transport names it:
    /// `play`, `pause`, `toggle` or `seek` with its position. The player and the
    /// engine both hear it, in `MediaPlayerLayers`.
    func handleRemote(_ command: String, _ value: Double) {
        onCommand?(command, value)
    }

    /// Publish what the panel shows: the page's title, the element's length and
    /// where its playhead is. Published on every frame, so the panel follows a
    /// seek or a pause the page made itself.
    func publish(title: String, element: MediaElement, player: AVPlayer) {
        self.title = title
        let seconds = player.currentTime().seconds
        MPNowPlayingInfoCenter.default().nowPlayingInfo = NowPlayingController.info(
            title: title,
            duration: element.duration,
            position: seconds.isFinite ? seconds : element.time,
            rate: player.rate
        )
        MPNowPlayingInfoCenter.default().playbackState = player.rate > 0 ? .playing : .paused
        if ProcessInfo.processInfo.environment["SF_MEDIA_LOG"] != nil {
            let line = "nowplaying: \"\(title)\" duration=\(element.duration) "
                + "position=\(seconds) rate=\(player.rate) \n"
            FileHandle.standardError.write(Data(line.utf8))
        }
    }

    /// The panel has nothing to show: the page has no player.
    func clear() {
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        MPNowPlayingInfoCenter.default().playbackState = .stopped
    }

    /// The dictionary the panel reads. Separate from the framework call so a
    /// test can pin it without a player.
    static func info(
        title: String,
        duration: Double,
        position: Double,
        rate: Float
    ) -> [String: Any] {
        var info: [String: Any] = [
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.video.rawValue,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: position,
            MPNowPlayingInfoPropertyPlaybackRate: Double(rate),
            MPMediaItemPropertyPlaybackDuration: duration,
        ]
        if !title.isEmpty {
            info[MPMediaItemPropertyTitle] = title
        }
        return info
    }
}
