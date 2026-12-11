# 0061 — The platform decoder decodes video

Status: accepted (2026-12-11). Implemented: ISO base media (`.mp4`) demuxing in
`swiftforge-media-codec`, H.264, HEVC, VP9 and AV1 decoding through macOS
VideoToolbox in `swiftforge-video-decode`, `<video>` metadata and transport over
an MP4 in `swiftforge-media`, and the picture painted inside the element's box
(`swiftforge-page`). Playback later moved to the shell's platform player for the
picture and the audio track (ADR 0066); this crate keeps the container read
(`canPlayType`, `videoWidth`, `videoHeight`, `duration`) and the decoder the
tests prove. Not implemented here: AAC or Opus decoding in Rust, an output
device in Rust, WebM/Matroska demuxing, Media Source Extensions, EME/DRM,
`captureStream`, WebCodecs, and video decoding on any target that is not macOS.
Next: MSE on top of the same sample path.

## Context

`swiftforge-media` could decode two containers, PCM `WAVE` and MJPEG `AVI`, both
in Rust, because both are simple enough to read whole. Everything a site actually
sends — H.264, VP9 or AV1 in an MP4 or a WebM — was refused with
`MEDIA_ERR_SRC_NOT_SUPPORTED`, and a `<video>` had no paint path at all.

The stream brief (`docs/plans/agents/04-graphics-media.md`) recorded the choice
as blocked on one decision: a platform codec or a bundled decoder. That decision
is what this ADR settles.

## Decision

**The engine decodes video through the operating system's codec service
(VideoToolbox on macOS), never through a bundled or vendored decoder.**

AGENTS.md rule 1 allows a platform library for an OS service and names codecs as
one, on the condition that it is documented. A decoder written from scratch for
H.264, VP9 and AV1 is years of work, and a third-party decoder compiled into the
engine is a licence and update burden the project does not need to carry.

The boundary stays where the existing rules put it:

- `swiftforge-media-codec` owns the containers (`.mp4` demuxing, plus `WAVE` and
  `AVI`), knows what a track is, and has no dependency of its own.
- `swiftforge-video-decode` owns the decoding. It depends on the container crate
  for a `VideoTrack`, takes samples, and answers straight RGBA frames. On a
  target that is not macOS it answers `is_supported == false` and an error, so a
  page hears `MEDIA_ERR_SRC_NOT_SUPPORTED` instead of a picture that never comes.
- `swiftforge-media` turns a source into an element state and a picture at the
  playhead; it never learns a pixel format.
- `swiftforge-page` paints the picture in the element's box, keyed by the
  version of the picture, so a new frame is damage and a still one is not.

A `<video>` is a replaced box (`BoxKind::Video`) sized from its `width`/`height`
attributes (300x150 by default) unless CSS sets a size — the same rule `<canvas>`
already followed.

## Traps this change found

- **The callback-record entry point is unusable on macOS 26/27.** Every
  `VTDecompressionSessionDecodeFrame` call returns `kVTParameterErr (-12902)`
  with a valid session and sample buffer; the same call through
  `VTDecompressionSessionDecodeFrameWithOutputHandler` decodes. A C program
  fails identically, so this is the OS, not the Rust FFI. The engine uses the
  handler, which is an Objective-C block with no captured state: a global block,
  built on the stack, so no copy helper and no lifetime are involved.
- **A decode is synchronous only with the asynchronous flag clear.** The
  handler then runs before the call returns, so the collector is read on the
  same thread, and two decodes never overlap (`DECODING` in
  `swiftforge-video-decode`).
- **VP9 and AV1 are not described by parameter sets.** Their configuration
  record (`vpcC`, `av1C`) goes into the format description's sample description
  atoms (`kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms`), and
  `VTRegisterSupplementalVideoDecoderIfAvailable` must run first; without both,
  session creation fails.
- **The decoder chooses the pixel format.** H.264 answers BGRA; VP9 and AV1
  answer bi-planar `420v`. `swiftforge-video-decode/src/colour.rs` reads both and
  expands chroma to the full range before the BT.601/709 matrix.
- **A seek needs a fresh session.** A decompression session keeps its reference
  pictures; `Decoder::reset` invalidates it and the next sample reopens it from
  the same format description.

## Consequences

- A red 64x64 H.264, VP9 or AV1 MP4 decodes to red pixels, end to end:
  `swiftforge-video-decode/tests/decode.rs` (one test per codec, plus the
  ten-frame sequence), `swiftforge-webapi/tests/media.rs` (metadata, transport,
  `canPlayType`, the picture) and `swiftforge-page/tests/media.rs` (the frame
  reaches the page pixels inside the box).
- Video decoding is a macOS capability. The Linux CI job builds and tests the
  demuxer and refuses decode with a named error; it does not decode. This is
  written here rather than hidden behind a skip.
- Nothing is benchmarked: there is no dated performance run for decoding, so no
  speed is claimed.
- `canPlayType` asks the decoder. `video/mp4; codecs="avc1..."` and
  `codecs="vp09..."` answer `probably` on macOS and `""` elsewhere; a bare
  `video/mp4` answers `maybe`; WebM answers `""` because the container is not
  demuxed yet.

## Alternatives

- **A bundled decoder** (`openh264`, `rav1d`, `vpx`). Rejected: licence and
  update surface, a second build system (cmake, nasm), and the pinned MSRV would
  move with it. The AVIF crates are already the one exception, pinned for that
  reason.
- **Decoding in Swift, in the shell.** Rejected: the renderer builds the display
  list, so the picture must exist before the shell paints, and the boundary rule
  keeps engine logic in Rust.
- **A fake `MediaSource` until a decoder exists.** Rejected by rule 2. MSE stays
  absent and the matrix says so.
- **Painting through a texture in the Metal probe.** Rejected for now: the
  software rasterizer is the reference path, and video goes through it first.
