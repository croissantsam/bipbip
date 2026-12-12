# 0077 — The shell lends the renderer the picture it paints

Status: accepted (2026-12-12). Implemented: the element's picture request in the
engine, the lend over the ABI and the IPC query, and the shell's
`AVPlayerItemVideoOutput` copy. The demand's timing is not settled yet: the
shell learns it from a painted frame, so a page that reads in a burst before
that frame still gets `InvalidStateError` (see Consequences).

## Context

ADR 0066 settled where a `<video>` plays: the shell's platform player paints it,
and the sandboxed renderer decodes nothing (the codec service is outside its
seatbelt, and receiving a decoded IOSurface in that profile crashes Apple's own
code).

ADR 0073 then gave a page `captureStream()` and `drawImage(video)`, both of which
read the element's picture through `frame_at`. In the sandboxed renderer that
picture does not exist, so a capture read rejected with `InvalidStateError` and
the page had nothing: seen on screen on 2026-12-11, the captured element read
`0x0` with `readyState` 2, its box stayed black, and the processor read failed
with "the captured element has no picture yet".

A page's right to those pixels is real. Only the shell has them.

## Decision

**The host that paints the picture lends it to the element.**

- The element records that the page wants its picture: `captureStream()`, a
  `drawImage(video)` read, or a frame callback asks for it. Nothing else pays for
  it. The media snapshot carries `needsPicture` per element.
- The shell reads that flag from the same snapshot it already places the player
  with (ADR 0066 phase 1). For such an element it adds an
  `AVPlayerItemVideoOutput` to that player's item, copies the frame at the
  playhead once per painted page frame, converts BGRA to straight RGBA8, and
  hands it to the engine through `sf_page_media_picture`.
- The picture crosses as `QueryKind::MediaPicture` (node, size, RGBA) and is
  stored on the element (`swiftforge_media::set_picture`). `frame_at` uses it
  when the engine's own decoder has no picture, so the page's capture, its
  canvas read and its `requestVideoFrameCallback` answer the pixels on screen.
  A read before any lend still rejects with `InvalidStateError`: no picture is
  invented.
- A size that does not match the bytes is refused at every step (the media
  crate, the query, the ABI), so a wrong-shaped picture never reaches a page.
- The picture belongs to one document's element, keyed like the element state
  `(document, node)`; the lend stops when the page stops asking or the element
  loses its player.

## What the app did on 2026-12-12

- The element's demand reached the shell (`needsPicture=true` in its snapshot)
  and the shell lent from its own timer, not from a painted frame: the lend no
  longer blocks the main thread (it is queued on the engine, one copy in flight
  at a time, freed after half a second even if the engine never answers).
- In 10 s the shell copied 141 frames and the engine took every one of them
  (64x64, answer `0`), while the page kept painting and kept reading: over 1001
  reads.
- The page still read `InvalidStateError` on every read. On screen the shell's
  player painted the video's box red and the page's canvas stayed black.
- So the picture reaches the engine but not the page's own read. One run showed
  the reads looking up two different document handles (two `Rc` pointers) while
  the lend stored under one of them; the in-process renderer test has a single
  document for both. The next slice is to find why the app has two documents
  for one page (or to key the lend by something both sides share) and to check
  the read's own element on the same key.

## Consequences

- Real pixels in a sandboxed renderer without widening its seatbelt: the codec
  stays outside, and only the host that already holds the picture copies it.
- The copy costs the shell one frame per painted page frame for the elements the
  page reads, and one RGBA clone per `frame_at` call in the renderer. A page
  that never reads a picture pays nothing. The copy is not yet throttled or
  shared through memory; that is the next slice if a large video makes it hurt.
- What the page reads is the frame at the player's playhead, which is the frame
  on screen: the two can differ by at most one displayed frame.
- A `data:` URL stays out: the shell's player opens no such URL, so an element
  the shell cannot play still lends no picture, and the matrix says so.
- `drawImage(video)` and `requestVideoFrameCallback` now work in a renderer page
  for the same reason, with no further work.

## Alternatives

- **Decode in the renderer with a wider sandbox.** Rejected in ADR 0066: the
  IOSurface handover crashes inside Apple's code, and the entitlement that might
  fix it is private.
- **Ship every video's pixels to the renderer as it plays.** It gives the same
  answer with no demand signal, and pays a full-frame copy per video per frame
  for pages that never read one.
- **A media service process of its own.** It is the shape a browser uses for
  many consumers at once; here there is one consumer, the page's own capture,
  and the shell already owns the player.
