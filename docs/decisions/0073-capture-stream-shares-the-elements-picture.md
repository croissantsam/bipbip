# 0071 — `captureStream()` shares the element's picture, one frame per read

Status: accepted (2026-12-11). Implemented: the `MediaStream` and
`MediaStreamTrack` objects, `MediaStreamTrackProcessor`, and the element's
`captureStream()`.

## Context

ADR 0061 left `captureStream` absent and the matrix said so. A page that
records or re-publishes the video it already plays cannot do it from a `<video>`
URL: it asks the element for a `MediaStream`.

The engine has the picture: `frame_at` gives the element's decoded frame at its
playhead, and WebCodecs (ADR 0070) already hands the page a `VideoFrame` over the
same pixels. What is missing is the stream and track objects and a way to read
the track.

## Decision

**The track carries the element's own picture; a read answers the current one.**

- `video.captureStream()` answers a new `MediaStream` with one live
  `MediaStreamTrack` of kind `video`. Its `label` is the element's `id`, its
  `getSettings()` carries the element's size, and `active` follows the track.
- The track is a real event target: `stop()` moves `readyState` to `ended` and
  fires `ended` on the track and `inactive` on its stream.
- `new MediaStreamTrackProcessor({ track }).readable.getReader().read()` answers
  `{ value: VideoFrame, done: false }`; after `stop()` it answers `{ done: true }`.
  The `VideoFrame` is WebCodecs' own object, with the element's playhead (in
  microseconds) as its timestamp.
- The capture crate (`swiftforge-capture`) takes the pictures through a closure
  its host supplies: the webapi binding reads the element through the same
  `frame_at` the page paints. The crate names no document, clock or decoder.
- `<audio>` does not get the method: an audio capture track is not read.

## Consequences

- Real capture through the page's normal path: the frame a reader gets is the
  frame the element shows, decoded once.
- **There is no frame queue.** A read between two pictures answers the same
  picture again, and a read before the element has one rejects with
  `InvalidStateError`. A real track holds a queue and a reader waits for the next
  frame; that is the next slice.
- No audio track, no `srcObject`, no `MediaRecorder` and no `RTCPeerConnection`:
  the stream has no other consumer yet. A page can read it, not publish it.
- The stream and its frames live as long as the page's objects: a track that is
  never stopped stays live, as a browser's does.

## Alternatives

- **`srcObject` so a second element plays the stream.** It is the natural
  consumer, but `swiftforge-media`'s element state would need a stream source,
  and its file is already over the hard file limit (rule 6). The queue and
  `srcObject` are one slice together, later.
- **A `MediaRecorder`.** It needs an encoder, and WebCodecs has no `VideoEncoder`
  yet; a recorder that produced a file without one would be fake.
- **Grab the RNB image directly from the decoder.** It would skip the stream
  object model and give a page a private hook rather than the API it asks for.
