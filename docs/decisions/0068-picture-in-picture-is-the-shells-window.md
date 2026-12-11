# 0068 — Picture-in-picture is the shell's window

Status: accepted (2026-12-11). Implemented: the engine's element state and
events, the snapshot flag, and the shell's `AVPictureInPictureController` on the
element's player layer.

## Context

ADR 0066 gave a `<video>` to the platform player: an `AVPlayerLayer` on the
element's box, with the engine authoritative for the transport and the events.
That ADR named picture-in-picture as one of the services the platform player
brings, and did not build it.

The engine already had the page surface: `video.requestPictureInPicture()`
records the element, `document.pictureInPictureElement` names it,
`document.exitPictureInPicture()` clears it, and `enterpictureinpicture` /
`leavepictureinpicture` fire. What was missing was the window, and the way back
from a window the user closes.

## Decision

**The engine owns the state; the shell shows the window.**

- `video.requestPictureInPicture()` records the element, takes the mode from any
  other element of the document, and fires `enterpictureinpicture`. The request
  is refused with `NotSupportedError` for an `<audio>` or a
  `disablePictureInPicture` element.
- `document.pictureInPictureElement`, `document.pictureInPictureEnabled` and
  `document.exitPictureInPicture()` are the page's surface. Exit clears the
  element and fires `leavepictureinpicture`.
- The media snapshot carries `pictureInPicture` per element. The shell reads it
  on every frame, starts the platform window on that element's own
  `AVPlayerLayer` (ADR 0066), and stops it when the flag turns false.
- The user closing the window is the shell's fact, not the page's. The shell
  sends `pip-exit` through `sf_page_media_command`. That runs the same state
  change as `document.exitPictureInPicture()`: the element clears and the page
  hears `leavepictureinpicture`.
- A request the shell cannot carry out is refused the same way: no player layer
  (a `data:` URL, or a source the platform player cannot open), a Mac without
  the window service, or a start that fails. The page never stays in a mode
  nothing shows.
- No new paint path and no codec authority move to the renderer. The window
  belongs to the same player that already paints the box, so the renderer's
  sandbox is unchanged.

## Consequences

- The window is only real where a host carries it. An in-process page with no
  shell records the request and fires the events, but no window appears. The
  macOS shell is the production host and always carries it or refuses it.
- `document.pictureInPictureEnabled` answers true: the engine supports the mode
  and its production host shows it. A host that cannot show the window must
  refuse the request (the shell's `pip-exit` path is that refusal); a capability
  negotiation before the page asks is not in this slice.
- `:picture-in-picture` is not matched by the cascade yet, and the chrome has no
  PiP button: the page's player asks, and the Mac's own controls and the
  window's own button answer.
- The engine tests carry the state machine
  (`swiftforge-webapi/tests/media.rs::picture_in_picture_names_the_element_and_exit_fires_the_event`)
  and the snapshot (`swiftforge-ffi/tests/media.rs::a_page_that_asks_for_picture_in_picture_says_so_in_the_snapshot`).
  The shell tests drive the window decision with a fake, so they need no window
  server (`macos/SwiftForgeAppTests/PictureInPictureTests.swift`):
  `testARequestOpensOneWindowAndLeavingClosesIt`,
  `testTheUserClosingTheWindowTellsTheEngine`,
  `testAnElementTheShellCannotPlayRefusesTheRequest`,
  `testAMachineWithoutTheWindowTellsTheEngineItCouldNotOpenIt`,
  `testAnElementThePageRemovedLosesItsWindow`.

## Alternatives

- **Draw the floating window in the engine.** It gives the same mode without the
  platform player, but it loses the system placement, the window controls, the
  full-screen behaviour and the media keys, and it would need a paint path the
  confined renderer cannot own. Rejected for the same reason as in ADR 0066.
- **Leave the mode absent.** Safe, but a video site's own PiP button would stay
  hidden or fail, and the platform player already provides the window. Rejected.
- **Resolve `requestPictureInPicture()` only when the window has opened.** It is
  more accurate, but the promise would wait on a host round trip the engine
  cannot observe, and the spec's rejection is for a request the page may not
  make, not for a window that opens a frame later. The refusal path covers the
  requests that cannot work at all.
