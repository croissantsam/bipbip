# 0080 — Screen capture sits behind the permission prompt

Status: accepted (2026-12-12). Implemented: `navigator.mediaDevices.getDisplayMedia`,
the `display-capture` prompt, the host's screen source, and the test that a
granted request answers one live video track. Not implemented: the shell's own
screen capture, an audio track, and a frame queue.

## Context

The container matrix listed `getDisplayMedia` and screen capture as absent, with
WebRTC, because the API is the entry point to screen sharing. The renderer is
sandboxed and can see no screen (ADR 0010), so a page that could call the API
would still have nothing to read. The missing pieces were the page object, the
prompt, and a way for the process that owns the screen to hand frames over.

## Decision

**`getDisplayMedia` raises the display-capture prompt, and only a granted answer
builds a stream from the host's screen source.**

- `navigator.mediaDevices` and its `getDisplayMedia` live in the page host
  (`swiftforge-webapi/src/display_capture.rs`). The call goes through the device
  crate's existing prompt path (`permissions::ask`), with a new
  `PermissionKind::DisplayCapture` named `display-capture`. The answer arrives
  as the page's next task, like every other prompt's answer.
- A refusal rejects the promise with `NotAllowedError`. A grant with no source
  installed rejects the same way, with the reason: a stream that can never show
  a picture is worse than an error a page can show.
- The host installs the screen with `WebContext::set_display_capture`: a frame
  source, its size, and a closure, exactly the shape `captureStream` already
  takes. `swiftforge-capture` builds the `MediaStream` with one live video
  track, so the page gets the same track object, `getSettings`, `stop` and
  `MediaStreamTrackProcessor` behaviour its own `captureStream` gives it.
- The renderer never captures a screen. The browser process owns the screen and
  supplies the frames; the engine neither fakes a picture nor refuses the API.

## Limits, stated rather than hidden

- **No real screen source in the shell yet.** The host hands over a source; the
  macOS ScreenCaptureKit source, and the FFI call that carries its pixels to a
  renderer, are the next slice. Until then the app has the prompt and the stream,
  and a granted request fails with a reason rather than a blank video.
- No audio track, no frame queue, and no constraints: `{ video: true }` and a
  size are accepted, a requested size is not applied, and `getDisplayMedia`
  ignores `audio`.
- A surface with nothing to show reads the same source again; a reader answers
  `InvalidStateError`, as it does for `captureStream`.

## Consequences

- The prompt and the stream are proven together:
  `swiftforge-host-tests/tests/capture.rs::a_granted_screen_capture_answers_one_video_track`
  installs a host source, grants the prompt, and checks one video track, its
  size, the `display-capture` prompt that was raised, and a red frame read
  through `MediaStreamTrackProcessor`. The frame is the host's, not a synthetic
  pattern made by the test path.
- The device crate owns one more permission name. `navigator.permissions.query`
  reports `display-capture` as `prompt`, `granted` or `denied`, and a remembered
  refusal stops a second prompt on every click.
- Nothing is benchmarked.

## Alternatives

- **Capture the screen inside the renderer.** Rejected: it breaks the sandbox
  (ADR 0010) and would give a web page the whole desktop behind no prompt.
- **Automatic grant, or a fake test source inside the engine.** Rejected by rule
  2: screen capture is exactly the capability a user must be asked about.
- **Build the stream in `swiftforge-capture`.** Rejected: the prompt and the
  page object belong to the host, and the capture crate deliberately names no
  document, clock or permission state. The host glue stays in the host.
