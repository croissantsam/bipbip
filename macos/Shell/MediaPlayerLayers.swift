// MediaPlayerLayers.swift — the page's video boxes, played by the platform.
//
// A `<video>` is a hole the native player paints (ADR 0066). The engine keeps
// the element and the transport; this file owns one `AVPlayerLayer` per element,
// puts it on the box the engine laid out, and follows the snapshot's playhead.
// The same player is what AirPlay, the Now Playing panel and the media keys
// hang off later, so nothing here paints pixels itself.

import AVFoundation
import AppKit
import QuartzCore

/// One player per media element, in a layer that clips them to the page.
final class MediaPlayerLayers {
    /// A player and the URL it was built for, so a changed `src` gets a new item.
    private final class Played {
        let layer = AVPlayerLayer()
        var player: AVPlayer
        var url: URL
        /// The floating window, once the page asks for one. Made on the first
        /// request, so a page that never uses picture-in-picture pays nothing.
        var picture: PictureInPicturePresenting?
        /// The frames this player copies for the engine, once the page reads
        /// them. Made on the first read, so a page that never captures pays
        /// nothing (ADR 0077).
        var output: AVPlayerItemVideoOutput?

        init(url: URL) {
            self.url = url
            player = Played.makePlayer(url: url)
            layer.player = player
            layer.videoGravity = .resize
            layer.backgroundColor = NSColor.black.cgColor
        }

        /// The player every element gets: its own audio track, and AirPlay.
        /// External playback is the route the AirPlay menu and the Now Playing
        /// panel use, so it is on (ADR 0066).
        static func makePlayer(url: URL) -> AVPlayer {
            let player = AVPlayer(url: url)
            player.allowsExternalPlayback = true
            return player
        }

        func replace(url: URL) {
            self.url = url
            player.pause()
            releaseOutput()
            player = Played.makePlayer(url: url)
            layer.player = player
        }

        /// Stop copying frames: the element has a new item, or the page stopped
        /// reading its picture.
        func releaseOutput() {
            if let output {
                player.currentItem?.remove(output)
            }
            output = nil
        }

        /// Whether the element was paused when its state was last applied.
        private var wasPaused = true

        /// Follow the page's sound: a `<video muted>` is heard as silence, and
        /// `volume` is the gain the element asked for.
        func applySound(muted: Bool, volume: Double) {
            player.isMuted = muted
            player.volume = Float(min(max(volume, 0), 1))
        }

        /// Start or stop the floating window the page asked for (ADR 0068).
        ///
        /// Answers false when the page asked and this machine has no window to
        /// make, so the caller can tell the engine the element never entered.
        /// `start()` is idempotent, so a request that stays true across frames
        /// opens one window, not one per frame.
        @discardableResult
        func followPictureInPicture(
            requested: Bool,
            make: (AVPlayerLayer) -> PictureInPicturePresenting?,
            onEnded: @escaping () -> Void
        ) -> Bool {
            if requested {
                if picture == nil { picture = make(layer) }
                guard let picture else { return false }
                picture.onEnded = onEnded
                picture.start()
            } else {
                picture?.stop()
            }
            return true
        }

        /// Follow the engine's transport: its `paused` decides play or pause, and
        /// the element's playhead is where the picture starts again.
        ///
        /// The player runs in real time, the engine's clock advances with the
        /// page's frames, so the two cannot be compared every frame: a drift
        /// while playing is the engine lagging, not a seek. The playhead is
        /// taken from the engine when playback starts and whenever the page is
        /// paused; the shell reports the player's time back through `report`.
        func sync(time: Double, paused: Bool, report: (Double) -> Void) {
            let now = player.currentTime().seconds
            if paused {
                if player.rate != 0 { player.pause() }
                if now.isFinite, abs(now - time) > 0.5 {
                    seek(to: time)
                }
            } else {
                if wasPaused {
                    if !now.isFinite || abs(now - time) > 0.5 { seek(to: time) }
                    player.play()
                } else if player.rate == 0 {
                    player.play()
                }
                report(now.isFinite ? now : time)
            }
            wasPaused = paused
        }

        private func seek(to time: Double) {
            player.seek(
                to: CMTime(seconds: time, preferredTimescale: 600),
                toleranceBefore: .zero,
                toleranceAfter: .zero
            )
        }
    }

    /// How a picture-in-picture window is made for an element's layer. The
    /// shell uses the platform one; a test replaces it with a fake that needs
    /// no window server.
    var makePictureInPicture: (UInt32, AVPlayerLayer) -> PictureInPicturePresenting? = {
        _, layer in SystemPictureInPicture(playerLayer: layer)
    }

    /// The layer the players live in: its bounds are the page's, so a video is
    /// clipped exactly where the page clips.
    let container = CALayer()

    private var played: [UInt32: Played] = [:]

    /// The Now Playing panel and the Mac's media keys, on this page's player.
    private let nowPlaying = NowPlayingController()

    /// Where a command goes besides the player: the engine, so the element's own
    /// `paused`, `currentTime` and events follow the Mac's controls.
    var onCommand: ((UInt32, String, Double) -> Void)?

    /// Where a picture goes when the page reads one: the engine, so a page's own
    /// `captureStream()` and canvas reads answer what is on screen (ADR 0077).
    /// The handler calls `done` when the engine took the picture.
    var onPicture: ((UInt32, Int, Int, Data, @escaping () -> Void) -> Void)?
    /// Where the shell asks the engine which elements read a picture.
    var onDemands: ((@escaping ([UInt32]) -> Void) -> Void)?

    /// The element the Mac's controls act on: the first ready video, else the
    /// first ready audio, in document order.
    private var primary: UInt32?
    /// What the player has for a debug run: its own audio track and the state
    /// the platform services read. `SF_MEDIA_LOG=1` prints it once per element.
    /// The MP4's audio track comes out of this player, not out of the engine
    /// (ADR 0066), so this is where it is checked.
    private func logAudio(_ player: AVPlayer, node: UInt32) {
        guard let asset = player.currentItem?.asset else { return }
        Task {
            let audio = (try? await asset.loadTracks(withMediaType: .audio))?.count ?? 0
            let line = "media: node=\(node) audio_tracks=\(audio) muted=\(player.isMuted) "
                + "volume=\(player.volume) external=\(player.allowsExternalPlayback)\n"
            FileHandle.standardError.write(Data(line.utf8))
        }
    }

    /// The last snapshot, so a command can republish the panel with the
    /// element's length without waiting for the next frame.
    private var lastElements: [UInt32: MediaElement] = [:]
    /// The page's title, from the frame the snapshot came with.
    private var title = ""

    init() {
        container.masksToBounds = true
        container.backgroundColor = NSColor.clear.cgColor
        nowPlaying.onCommand = { [weak self] command, value in
            self?.remoteCommand(command, value: value)
        }
    }

    /// A command from the panel or the keyboard: move the player and tell the
    /// engine, in that order, so the next snapshot already agrees.
    func remoteCommand(_ command: String, value: Double = 0) {
        guard let node = primary, let entry = played[node] else { return }
        switch command {
        case "play":
            entry.player.play()
            onCommand?(node, "play", 0)
        case "pause":
            entry.player.pause()
            onCommand?(node, "pause", 0)
        case "toggle":
            if entry.player.rate > 0 {
                entry.player.pause()
                onCommand?(node, "pause", 0)
            } else {
                entry.player.play()
                onCommand?(node, "play", 0)
            }
        case "seek":
            entry.player.seek(
                to: CMTime(seconds: value, preferredTimescale: 600),
                toleranceBefore: .zero,
                toleranceAfter: .zero
            )
            onCommand?(node, "seek", value)
        default:
            break
        }
        if let element = lastElements[node] {
            nowPlaying.publish(title: title, element: element, player: entry.player)
        }
    }

    /// Put one layer on each ready element's box and drive its transport.
    ///
    /// `bounds` is the view's rect and `engineSize` the frame's size in engine
    /// pixels, so the box scales the way the frame does. The view is unflipped
    /// and engine y grows downwards, so each box is flipped into view space.
    /// Elements this frame no longer reports lose their layer: a page that
    /// removed a video leaves no picture behind.
    func present(
        _ elements: [MediaElement],
        in bounds: CGRect,
        engineSize: CGSize,
        title: String = ""
    ) {
        self.title = title
        lastElements = Dictionary(
            elements.map { ($0.node, $0) },
            uniquingKeysWith: { first, _ in first }
        )
        primary = primaryNode(in: elements)
        if ProcessInfo.processInfo.environment["SF_MEDIA_LOG"] != nil {
            for element in elements {
                let line = "media: node=\(element.node) ready=\(element.ready) "
                    + "needsPicture=\(element.needsPicture) "
                    + "url=\(element.url) box=\(element.rect) paused=\(element.paused) "
                    + "page_muted=\(element.muted) page_volume=\(element.volume) "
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
                if ProcessInfo.processInfo.environment["SF_MEDIA_LOG"] != nil {
                    logAudio(entry.player, node: element.node)
                }
            }
            let box = MediaPlayerLayers.layerBox(for: element, in: bounds, scale: scale)
            entry.layer.frame = box
            entry.layer.videoGravity = MediaPlayerLayers.gravity(for: element)
            entry.layer.isHidden = box.isEmpty
            entry.applySound(muted: element.muted, volume: element.volume)
            entry.sync(time: element.time, paused: element.paused) { seconds in
                // The shell executes the transport, so it reports the playhead
                // back: the element's `currentTime` and its `timeupdate` events
                // then follow the player (ADR 0066).
                self.onCommand?(element.node, "seek", seconds)
            }
            if !element.needsPicture {
                // The page stopped reading the picture: stop copying frames.
                entry.releaseOutput()
            }
        }
        // A page that waits for its first picture must get one without waiting
        // for its next repaint: the copy runs on its own tick while any element
        // is read (ADR 0077).
        if elements.contains(where: { $0.ready && $0.playableURL != nil }) {
            startLending()
        } else {
            stopLending()
        }
        // Picture-in-picture: the page's request is the element's state, so it
        // is followed on every frame (ADR 0068). A window the user closes comes
        // back as `pip-exit`, which clears the element and fires
        // `leavepictureinpicture`. An element the shell cannot play (a `data:`
        // URL, no source) has no window to sit in, so the request is refused
        // instead of leaving the page in a mode nothing shows.
        for element in elements {
            guard element.pictureInPicture else {
                played[element.node]?.followPictureInPicture(
                    requested: false,
                    make: { layer in self.makePictureInPicture(element.node, layer) },
                    onEnded: {}
                )
                continue
            }
            let node = element.node
            let shown = played[node]?.followPictureInPicture(
                requested: true,
                make: { layer in self.makePictureInPicture(node, layer) }
            ) { [weak self] in
                // The user closed the window: the page leaves too.
                self?.onCommand?(node, "pip-exit", 0)
            }
            if shown != true {
                onCommand?(node, "pip-exit", 0)
            }
        }
        for node in played.keys where !seen.contains(node) {
            played[node]?.picture?.stop()
            played[node]?.layer.removeFromSuperlayer()
            played[node] = nil
        }
        // The panel shows the element the Mac's controls act on, and stops
        // showing anything when the page has no player left.
        if let node = primary, let entry = played[node], let element = lastElements[node] {
            nowPlaying.publish(title: title, element: element, player: entry.player)
        } else {
            nowPlaying.clear()
        }
    }

    /// How the player scales the picture inside its layer: the page's
    /// `object-fit`, on the layer that carries its box.
    static func gravity(for element: MediaElement) -> AVLayerVideoGravity {
        switch element.objectFit {
        case "contain":
            return .resizeAspect
        case "cover":
            return .resizeAspectFill
        case "none":
            // The natural size, inside a layer clipped to the box.
            return .resize
        case "scale-down":
            return .resizeAspect
        default:
            return .resize
        }
    }

    /// The layer's rectangle: the element's box, except for `object-fit: none`
    /// where the layer takes the picture's own size, centred and clipped.
    static func layerBox(
        for element: MediaElement,
        in bounds: CGRect,
        scale: CGFloat
    ) -> CGRect {
        let box = MediaGeometry.viewBox(element.rect, in: bounds, scale: scale)
        guard element.objectFit == "none",
              element.naturalWidth > 0, element.naturalHeight > 0
        else { return box }
        let width = CGFloat(element.naturalWidth) * scale
        let height = CGFloat(element.naturalHeight) * scale
        return CGRect(
            x: box.minX + (box.width - width) / 2,
            y: box.minY + (box.height - height) / 2,
            width: width,
            height: height
        )
    }

    /// The first ready video of the frame, else the first ready audio. A page
    /// with several videos gives the Mac's play/pause key the first one, which
    /// is the one a reader means by "the video on the page".
    private func primaryNode(in elements: [MediaElement]) -> UInt32? {
        let playable = elements.filter { $0.ready && $0.playableURL != nil }
        return (playable.first { $0.tag == "video" } ?? playable.first)?.node
    }

    /// The tick that lends pictures while a page reads them.
    private var lendTimer: Timer?
    /// One lend in flight: the engine call is queued, so a second copy must not
    /// pile up behind a page that paints a long frame.
    private var lending = false
    /// The nodes whose page read a picture and no picture has been lent yet.
    /// The copy retries on the next tick: a player that just started has no
    /// frame at the moment of the read.
    private var wanted: Set<UInt32> = []

    /// Start the copy loop: one frame per tick for every element the page reads.
    ///
    /// The demand arrives in the snapshot, but the copy must not wait for the
    /// next page frame: a page whose script is waiting for its first captured
    /// picture would wait for a repaint it does not cause.
    private func startLending() {
        guard lendTimer == nil else { return }
        let timer = Timer(timeInterval: 1.0 / 15.0, repeats: true) { [weak self] _ in
            self?.lendNeededPictures()
        }
        // Common modes: a page that scrolls or drags still lends its picture.
        RunLoop.main.add(timer, forMode: .common)
        lendTimer = timer
    }

    /// Stop the copy loop: no element is read any more.
    private func stopLending() {
        guard lendTimer != nil else { return }
        lendTimer?.invalidate()
        lendTimer = nil
    }

    /// One pass of the copy loop: ask the engine which elements read a picture,
    /// then lend one of them.
    ///
    /// The demand comes from the engine at the moment of the read, so a page
    /// that waits for its first captured picture does not wait for a repaint.
    /// The engine call is queued, so one pass is in flight at a time.
    private func lendNeededPictures() {
        guard !lending, let onDemands else { return }
        lending = true
        onDemands { [weak self] nodes in
            guard let self else { return }
            self.lending = false
            self.wanted.formUnion(nodes)
            self.lendWanted()
        }
    }

    /// Copy and hand over the picture of the first node that waits for one.
    ///
    /// A node stays in the set until a picture goes out, so a read that comes
    /// before the player has a frame is answered by the next tick.
    private func lendWanted() {
        for node in wanted.sorted() {
            guard let entry = played[node] else {
                // The page may read its picture before the shell has a player for
                // the element: the demand waits for the player instead of being
                // dropped, and goes away when the page stops reporting the
                // element (ADR 0077).
                if lastElements[node] == nil {
                    wanted.remove(node)
                }
                continue
            }
            guard let (width, height, rgba) = copyPicture(node, entry) else { continue }
            wanted.remove(node)
            onPicture?(node, width, height, rgba) {}
            return
        }
    }

    /// Drop every player. Called when the page goes away: nothing may keep
    /// playing off screen.
    func removeAll() {
        stopLending()
        wanted.removeAll()
        for entry in played.values {
            entry.picture?.stop()
            entry.releaseOutput()
            entry.player.pause()
            entry.layer.removeFromSuperlayer()
        }
        played.removeAll()
    }

    /// Lend the engine the picture this element shows (ADR 0077).
    ///
    /// A confined renderer decodes nothing (ADR 0066), so a page's
    /// `captureStream()` and its `drawImage(video)` would find no picture. The
    /// player already has the frame: a video output on its item copies the one
    /// at the playhead, and the engine answers the page with those pixels.
    private func copyPicture(_ node: UInt32, _ entry: Played) -> (Int, Int, Data)? {
        guard let item = entry.player.currentItem else { return nil }
        if entry.output == nil {
            let output = AVPlayerItemVideoOutput(pixelBufferAttributes: [
                kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            ])
            item.add(output)
            entry.output = output
        }
        guard let output = entry.output else { return nil }
        // The picture at the playhead, whether the player moved or not: a page
        // that captures a paused video reads the frame it shows. A player with
        // no frame yet answers nil, and then nothing is lent.
        // The time the output has a picture for, not the player's reading: the
        // two differ by the display latency, and a copy asks for an exact time.
        let host = CACurrentMediaTime()
        var time = output.itemTime(forHostTime: host)
        if !time.isValid {
            time = entry.player.currentTime()
        }
        let buffer = output.copyPixelBuffer(forItemTime: time, itemTimeForDisplay: nil)
        guard let buffer, let rgba = MediaPlayerLayers.rgba(from: buffer) else {
            return nil
        }
        return (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), rgba)
    }

    /// One pixel buffer as straight RGBA8, row by row: the engine's own format.
    ///
    /// The buffer arrives as BGRA with its own row stride, so each row is
    /// copied with its channels put in the engine's order.
    static func rgba(from buffer: CVPixelBuffer) -> Data? {
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let width = CVPixelBufferGetWidth(buffer)
        let height = CVPixelBufferGetHeight(buffer)
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        guard width > 0, height > 0, let base = CVPixelBufferGetBaseAddress(buffer) else {
            return nil
        }
        var out = Data(count: width * height * 4)
        out.withUnsafeMutableBytes { raw in
            guard let dst = raw.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return }
            let src = base.assumingMemoryBound(to: UInt8.self)
            for y in 0..<height {
                let row = src + y * stride
                let line = dst + y * width * 4
                for x in 0..<width {
                    // BGRA in memory: the red and blue channels swap places.
                    line[x * 4] = row[x * 4 + 2]
                    line[x * 4 + 1] = row[x * 4 + 1]
                    line[x * 4 + 2] = row[x * 4]
                    line[x * 4 + 3] = row[x * 4 + 3]
                }
            }
        }
        return out
    }

    /// Where the layer of `node` sits, or nil when it has none: what a test
    /// reads to check the box, and what a future overlay can ask for.
    func layerFrame(_ node: UInt32) -> CGRect? {
        played[node]?.layer.frame
    }

    /// What the player does with sound, or nil when the node has no player:
    /// what a test reads to check that a muted page is silent.
    func sound(_ node: UInt32) -> (muted: Bool, volume: Float)? {
        guard let entry = played[node] else { return nil }
        return (entry.player.isMuted, entry.player.volume)
    }

    /// Whether `node` has its floating window now: what a test reads instead of
    /// asking the window server.
    func pictureInPictureActive(_ node: UInt32) -> Bool {
        played[node]?.picture?.isActive ?? false
    }
}
