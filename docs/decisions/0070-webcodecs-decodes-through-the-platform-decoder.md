# 0070 — WebCodecs decodes through the platform decoder

Status: accepted (2026-12-11). Implemented: `VideoDecoder`, `EncodedVideoChunk`
and `VideoFrame`, in the new crate `swiftforge-webcodecs`.

## Context

ADR 0061 left WebCodecs absent and named it in the matrix. A page that decodes
its own stream (an editor, a player with its own demuxer, a site that mixes
frames into a canvas) cannot use a `<video>`: it needs the decoder itself.

The engine already decodes video: `swiftforge-video-decode` builds a platform
session from a codec and its configuration record (`avcC`, `hvcC`, `vpcC`,
`av1C`) and answers straight RGBA. WebCodecs needs a page surface over exactly
that, and a second family means a second crate (rule 7).

## Decision

**`swiftforge-webcodecs` is a thin page surface over the platform decoder.**

- `new VideoDecoder({ output, error })`; `configure({ codec, description,
  codedWidth, codedHeight })` builds a `VideoTrack` from the codec string and the
  record, then a platform session. A codec this machine cannot decode, or one
  the engine does not name, refuses `configure` with a `NotSupportedError`, never
  a decoder that accepts chunks and outputs nothing.
- `decode(chunk)` reads the chunk's bytes and decodes one sample. When the sample
  completes a picture, the `output` callback receives a `VideoFrame`.
- `new EncodedVideoChunk({ type, timestamp, data })` takes `key` or `delta`,
  and keeps the page's timestamp in microseconds, as the spec does.
- `VideoFrame` carries the picture's size, `format: "RGBA"`, its timestamp,
  `allocationSize()`, `copyTo(destination)` and `close()`. `copyTo` writes the
  RGBA bytes straight into the page's buffer and answers a settled promise.
- `flush()` answers a settled promise and `close()` drops the session and sets
  `state` to `closed`. `decodeQueueSize` stays 0.
- The crate takes nothing from the host: no clock, no fetch, no event dispatch.
  The page's objects are the JS runtime's, the decoder is the platform's.

## Consequences

- Real decoding through the page's normal path: the same session the element
  uses, the same configuration record a container carries, the same pixels.
- **The output callback runs inside `decode`.** There is no decoder queue
  thread, so a page that expects the callback after its script returns still
  gets all pictures, but `flush` has nothing to wait for. That is a documented
  limit, not a hidden one; a queue is the next slice.
- No `VideoEncoder`, no `AudioDecoder`/`AudioEncoder`, no `VideoFrame` built from
  a canvas or an image, and no `copyTo` crop or resize options.
- On a target without the platform decoder, `configure` refuses by name: the
  crate does not carry a software decoder.
- A page's frames are held until `close()`; a loop that never closes keeps its
  pictures alive, exactly as the spec's close requirement says.

## Alternatives

- **Decode inside `swiftforge-media`.** It would reuse the element's state record
  and its `Frame` slot, but WebCodecs is a second API family and the element has
  no `VideoDecoder`; rule 7 asks for its own crate.
- **Put the objects in `swiftforge-webapi`.** The page surface lives there for
  other families, but the codec-string and configuration-record reading is
  engine logic that deserves a test without an interpreter. The crate gets its
  test through `swiftforge-webapi`, where a page is.
- **A software decoder so Linux agrees.** That is a second decoder with its own
  correctness surface; the project decodes through the OS service (rule 1) and
  refuses by name elsewhere.
