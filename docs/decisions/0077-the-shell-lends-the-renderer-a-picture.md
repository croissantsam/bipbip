# 0077 — The shell lends the renderer the picture it paints

Status: accepted (2026-12-12). Implemented: the element's picture request in the
engine, the lend over the ABI and the IPC query, the shell's
`AVPlayerItemVideoOutput` copy, and the demand that travels at the moment of the
read. Seen on screen in the app with the confined renderer: a captured track
reads the video's own 64x64 red frame.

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
- The demand does not wait for a painted frame. At the moment of the read the
  renderer sends `Message::MediaPictureWanted { node }`, the browser queues the
  node, and the shell asks for it on its own tick with
  `sf_page_media_demands` (up to 32 ids per call). One measured run showed why
  that matters: the reads and the lend did land on the same document and node,
  but the shell only learned of the demand when the page had stopped reading.
  With the message, `swiftforge-renderer/tests/media_picture.rs::a_read_tells_the_host_at_once_that_the_page_wants_a_picture`
  proves the host has the node right after the read.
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
- A demand that arrives before the shell has a player for the element waits for
  that player instead of being dropped: it goes away only when the page stops
  reporting the element. A page asks for the picture once, at `captureStream()`,
  so a dropped demand would leave every later read with no picture.

## What the app did on 2026-12-12

- One run printed the key on both sides: the lend stored under document
  `0x…b50`, node 10, and the reads looked up the same document and node. So the
  key was right, and the cause was the demand's timing: the lend arrived after
  the page's last read (one store, 2000 reads before it).
- The demand now travels as a message at the moment of the read. In the app the
  shell logged `demands [10]` on its first tick after the read, and the picture
  went out on the retry that followed (a player that just started has no frame
  at that instant, so the shell keeps the node and copies on the next tick).
- Seen on screen with the confined renderer (no `SF_RENDERER`): the video's box
  is red, the page read 664 979 frames of `64x64` through `captureStream`, and
  the engine logged `frame #1 64x64 first=254,0,0,255` — the captured frame is
  the red picture, not an invented one.
- The logs of that measure (the key on both sides, the shell's demand lines,
  the frame counter) were temporary, under `SF_MEDIA_LOG`; they are removed, so
  this record is the evidence, not a switch to set again.
- After the logs came out, the page counts its own reads in the text it paints:
  with the confined renderer and the video's box red, that line read
  `reads=670 ok=600 fail=70 last=ok 64x64 px=254,0,0`. So `captureStream` still
  reads the picture with no diagnostic switch set, and the page itself is the
  evidence.
- Reading that count also found a second fault: a demand that arrived before the
  shell had a player for the element was dropped, and the page (which asks once)
  then read nothing forever. The shell now keeps such a demand, as above.
- A captured frame paints: a `VideoFrame` is a `drawImage` source, so a canvas
  takes the frame's own pixels and a page can show what it reads
  (`swiftforge-host-tests/tests/capture.rs::a_captured_frame_draws_into_a_canvas`).
- An element that plays a captured stream (`srcObject`) is the page's own: a
  stream has no URL for the shell's player to open, so the page paints that
  element from the stream's picture instead of leaving a hole. The element also
  takes the stream's picture when the page reads its size, so it answers the
  real `videoWidth` and `readyState` 4 and not `0x0`
  (`swiftforge-renderer/tests/media_picture.rs::a_stream_element_answers_the_picture_its_host_lends`).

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
