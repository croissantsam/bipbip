# 0066 — Media plays through the platform player

Status: accepted (2026-12-11). Implemented: phases 1 and 2 (2026-12-11). This
ADR settles where a `<video>` plays, and the phases that get there. Phase 1 (the
engine's media snapshot on the FFI boundary) and phase 2 (the shell's
`AVPlayerLayer` on the box) are in.

## Context

ADR 0061 gave the engine a real decoder for an MP4 (H.264, HEVC, VP9, AV1
through VideoToolbox) and a paint path. It works, and it works in only one
place: the in-process engine.

The production shell runs the page in a sandboxed renderer (ADR 0010). There,
the decoder fails, and the two failures are now understood:

1. **`VTDecompressionSessionCreate` returns `kVTVideoDecoderMalfunctionErr`
   (-12911).** The renderer's seatbelt profile (`swiftforge-renderer/src/
   sandbox.rs`) is `(deny default)` with a two-name Mach allowlist, so the
   decoder's service (`com.apple.coremedia.videodecoder`) cannot be looked up.
   Allowing three lookups makes the session succeed: the element then reports
   `readyState=4`, `videoWidth=640`, `duration=4` and a moving `currentTime`.
2. **The picture then crashes the process.** A decoded frame comes back from
   the decoder's XPC service as an IOSurface. Receiving it in the confined
   renderer makes Apple's own code fault: `FigPixelBufferRecipientCopyPixelBuffer
   FromXPCMessage` → `-[IOSurface initWithMachPort:]` → `_ioSurfaceConnectInternal`
   → `CFBundleCopyBundleURL` → SIGSEGV. Allowing the IOSurface IOKit client and
   the sealed-system-volume read path changes the failure and does not fix it.

Even with both fixed, the software rasterizer could still not give what a video
element is expected to give on macOS: AirPlay, the Now Playing panel, the
keyboard's play/pause keys, picture-in-picture. Those are services of the
platform player. The engine's own pixel path never had them and never will.

## Decision

**The shell plays media, with the platform player.** A `<video>` becomes an
`AVPlayerLayer` owned by the macOS shell and positioned on the element's box.
The engine keeps the element, its transport contract and its events.

- The platform player is AVFoundation (`AVPlayer`, `AVPlayerLayer`). Rule 1
  allows a platform library for an OS service and names codecs; this player is
  that service, and it is documented here and in `crate-map.md`.
- The engine stays authoritative for the document: `currentTime`, `duration`,
  `paused`, `play()`, `pause()`, `seek`, `volume`, plus the media events. The
  shell executes the transport and reports the playhead back.
- The engine's renderer stops decoding video for display. It keeps one job from
  ADR 0061: reading the container for `canPlayType`, `videoWidth`,
  `videoHeight` and `duration`, so the element answers before playback starts.
- The renderer's sandbox keeps its strict profile: no codec Mach service, no
  IOKit, no IOSurface. Page content never gains the authority the platform
  player needs.
- AirPlay, Now Playing (`MPNowPlayingInfoCenter`), the media keys
  (`MPRemoteCommandCenter`) and PiP are wired in the shell, on top of the same
  player.

## Phases

1. **The engine's media snapshot.** A page answers, per media element: the
   resolved URL, the box rect, `paused`, `currentTime`, `duration`, the natural
   size and a ready flag. It accepts play, pause and seek. Named tests in
   `swiftforge-ffi` prove the snapshot and the commands; the element's own
   tests already cover the transport.
2. **The shell's player.** One `AVPlayerLayer` per visible element, placed on
   the box, clipped by the page's scroll and layout, and driven by the
   snapshot. Now Playing and the remote commands are wired to the same state.
3. **The matrix.** `parity.md` 3.6 says the picture is the platform player's;
   audio becomes real through the same player, which retires the "no output
   device" note for a video's own track. MSE and EME stay absent.
4. **The retirement of the paint path.** `swiftforge-page`'s `add_video_paints`
   goes away once phase 2 lands. `swiftforge-video-decode` keeps
   `canPlayType`/metadata; its decode entry points stay because the tests that
   prove the platform decoder still earn their keep, and a future canvas or
   `WebCodecs` path can reuse them.

## Consequences

- A `<video>` box is a hole the native layer paints. Its stacking, `object-fit`
  and clipped corners belong to the shell, not to the display list.
- The renderer no longer needs codec authority, so the sandbox stays as narrow
  as it is today.
- The end-to-end proof of a playing video moves to the shell: a smoke run that
  loads a page with an MP4 and reports the player's state. A Rust test cannot
  claim it any more, and `parity.md` must name the shell test.
- A page that draws a video into a canvas (`drawImage(video)`) still needs a
  pixel path; it is out of scope here and stays absent until a platform
  `AVPlayerItemVideoOutput` path exists.

## Alternatives

- **Decode in the browser process and ship RGBA frames to the renderer.** It
  keeps the page monolithic and fixes the crash, but it adds a media service,
  an IPC channel for full frames, and it still gives no AirPlay, PiP or media
  keys. Rejected as the destination; it would be a detour.
- **Widen the renderer's sandbox until the IOSurface handover works.** The
  handover crashes inside Apple's code, and the entitlement it may want is
  private. Widening also hands page content the codec and the GPU.
- **A native player in the shell for everything, including `drawImage`.** That
  needs `AVPlayerItemVideoOutput`, which is a later phase, not this one.
