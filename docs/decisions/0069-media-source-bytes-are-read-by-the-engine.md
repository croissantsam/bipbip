# 0069 — Media Source bytes are read by the engine, one whole file per source

Status: accepted (2026-12-11). Implemented: the page's `MediaSource` and
`SourceBuffer` surface, `URL.createObjectURL`, and the element's read of the
appended bytes.

## Context

ADR 0061 left Media Source Extensions absent, and the matrix said so. A video
site that builds its own buffer cannot start with a `src` URL: it creates a
`MediaSource`, appends media to a `SourceBuffer`, and gives the element the
object URL.

The engine already has the path that matters: a coded video track (MP4, WebM,
Matroska) whose samples the platform decoder turns into a picture, with the
element's playhead and events on the document clock. What MSE needs is a way for
a page's own bytes to enter that path, and a page surface around them.

## Decision

**The page's appended bytes are the element's source.**

- `new MediaSource()` makes a source in `swiftforge-media`'s `media_source`
  module. `URL.createObjectURL(mediaSource)` answers
  `blob:swiftforge/<n>`; `URL.revokeObjectURL(url)` drops it.
- `addSourceBuffer(type)` accepts the containers the demuxer reads
  (`video/mp4`, `video/webm`, `video/x-matroska`) and throws for anything else.
  The `SourceBuffer` carries `mime`, `mode`, `updating`, `timestampOffset`,
  `appendWindowStart`/`End` and `error`, and is an event target, so
  `updateend` and `error` fire the way a page listens for them.
- `appendBuffer(buffer)` takes an `ArrayBuffer` or a byte typed array. The bytes
  go to the source, a generation counter moves, and `updateend` follows as a
  task. Bytes that are not a container this crate reads, or a second append to
  the same source, are refused on the buffer's `error` with a
  `NotSupportedError`, then `error` fires: no silent empty source.
- `endOfStream()` sets `readyState` to `ended` and fires `sourceended`.
- The element resolves its `src` before fetching: a `blob:` URL this page made
  gives the appended bytes, and the coded path is the one a `src` URL uses. A
  new generation reloads the element; an empty source waits, with no error, for
  the first append. An object URL the page revoked, or never made, is
  `MEDIA_ERR_SRC_NOT_SUPPORTED`.

## Consequences

- Real MSE streaming starts here: the same bytes a site appends are demuxed by
  the engine, its samples decode on the platform, and the picture reaches the
  page's box.
- **This slice reads one complete file per source.** A real MSE stream is a
  sequence of fragmented segments (an init segment, then `moof`/`mdat` pairs),
  which needs a fragmented-MP4 reader this crate does not have yet. A second
  append would concatenate a second whole file onto the first, so it is refused
  with the reason rather than read as if it were a segment.
- One `SourceBuffer` per source; `sourceopen`/`sourceclose` are not fired (the
  source starts `open`); `buffered`, `remove()` and `changeType()` are absent.
  A page that checks for them sees the absence, not a stub.
- The object URL exists only in the engine. A shell's platform player is given
  the `blob:` URL and cannot open it: the picture is the engine's own decoded
  one, which is why the whole-file slice works for the codecs the engine decodes
  and not for VP8/VP9.
- No audio track, as before: the appended file's audio is not read.

## Alternatives

- **A fake `MediaSource` that stores strings until the page gives up.** Rejected
  by rule 2: it would pass a feature gate and play nothing.
- **Fragmented-MP4 parsing in the first slice.** It is the real shape of MSE,
  but it needs a box reader for `moof`/`trun`/`tfdt`, sample tables spread over
  segments and a demuxer that appends to a track. That is its own project; this
  slice proves the page surface and the byte path under it first.
- **Hand the object URL to the shell's `AVPlayer`.** It cannot open a `blob:`
  URL that only the engine knows, and it would move codec authority out of the
  engine. Rejected for the same reason as ADR 0066's paint path.
