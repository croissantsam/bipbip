# 0071 — `captureStream()` shares the element's picture, one frame per read

Status: accepted (2026-12-11). Implemented: the `MediaStream` and
`MediaStreamTrack` objects, `MediaStreamTrackProcessor`, the element's
`captureStream()`, and a `<video srcObject>` that plays the stream.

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
  fires `ended` on the track and `inactive` on its stream. It then releases what
  the track held — its picture closure, its stream entry and its listeners — so a
  loop that captures and stops does not grow. A page that keeps the object still
  reads `ended`, and a reader answers `done`.
- `video.srcObject = stream` plays the stream in a `<video>`: the element asks
  the stream for its current picture, answers `duration` Infinity and
  `readyState` 4 once a picture exists, and clears the stream on `null`. A `null`
  write clears the stream and the `src` attribute is the source again, loading
  as it did before the stream.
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
- No audio track, no `MediaRecorder` and no `RTCPeerConnection`: a page can read
  a stream and play it in a `<video>`, but it cannot record it or send it.
- The stream and its frames live as long as the page's objects: a track that is
  never stopped stays live, as a browser's does.
- A stream that stops while an element plays it leaves that element with its
  last size, no new picture and no `ended` event. A browser ends the element;
  this slice does not, and says so.

## Alternatives

- **`srcObject` implemented inside `swiftforge-media`'s element file.** It is
  where the element state lives, but that file was already over the hard file
  limit (rule 6), so the source handling moved to `source.rs` first and the
  element takes a closure (`StreamSource`) instead of a stream object. That
  keeps the dependency one-way: the media crate never names the capture crate.
- **A `MediaRecorder`.** It needs an encoder, and WebCodecs has no `VideoEncoder`
  yet; a recorder that produced a file without one would be fake.
- **Grab the RNB image directly from the decoder.** It would skip the stream
  object model and give a page a private hook rather than the API it asks for.
