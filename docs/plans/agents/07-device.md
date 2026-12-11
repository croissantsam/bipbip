# Stream 07 — device, permissions and real time (plan step 12)

Mission: let a page ask for the camera, a position, a notification or the
clipboard — through a prompt the user answers, never on its own.

Own: `rust/crates/swiftforge-ffi/**`, `rust/crates/swiftforge-ipc/**`,
`rust/crates/swiftforge-browser/src/**`, `rust/crates/swiftforge-renderer/**`,
`swiftforge-page/src/permissions.rs`,
`swiftforge-webapi/src/context/install/fullscreen.rs`,
`swiftforge-webapi/tests/{geolocation,notifications,clipboard,webrtc}.rs`,
`swiftforge-page/tests/{permissions,fullscreen}.rs`,
`macos/Shell/PermissionPrompt.swift`.

Do not touch: `macos/Shell/EngineBridge.swift` and the rest of the shell (stream
08; report the wrapper), `swiftforge-page/src/interactive.rs`, `swiftforge-net`,
the engine crates owned by other streams.

## Status on 2026-12-10 — done

| Item | Test |
|---|---|
| Geolocation, notifications and clipboard behind the in-process prompt | `swiftforge-webapi/tests/geolocation.rs::a_granted_position_request_reports_the_host_position`, `a_denied_position_request_reports_permission_denied_and_no_fix`, `notifications.rs::a_granted_notification_reaches_the_shell_once`, `clipboard.rs::text_written_by_the_page_reads_back_from_the_host_clipboard` |
| **The prompt of a real (out-of-process) page, end to end**: `NeedPermission` carries a request id and a detail, `PermissionAnswer` answers it, the renderer defers while it waits, the browser queues unshown prompts, the FFI pumps them to the shell's callback and sends the answer back | `swiftforge-renderer/tests/ffi_remote.rs::a_prompt_from_a_renderer_page_reaches_the_shell_and_its_denial_returns` (a real renderer process; the denial reaches the page's own error callback; no prompt is shown before a handler exists; an id settled twice is refused) |
| The shell installs the handler on every page | `Page.installPermissionPromptHandler` in `EngineBridge.swift`, called from `makePage()`; `macos/Shell/PermissionPrompt.swift` shows the alert and answers |

`swiftforge-renderer/src/lib.rs` gave up 352 lines to a new `damage.rs` while
this landed (1894 → 1542).

| **Fullscreen** (2026-12-11): `requestFullscreen`, `exitFullscreen`, `fullscreenElement`, `fullscreenEnabled`, `fullscreenchange`, `Escape` leaves it | `swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`, `a_script_can_leave_fullscreen_and_a_second_request_fires_one_change` |

## Work, in this order

1. **Fullscreen — done 2026-12-11**, except the shell half: the state lives in
   `swiftforge-webapi/src/fullscreen.rs`, the page reads it through
   `InteractivePage::is_fullscreen`/`fullscreen_element`, and nothing in
   `macos/Shell/` resizes the window or reads the state yet. That is the item
   that is left. Needs three files that are outside this brief's hold this
   round: `swiftforge-webapi/src/dom/handle.rs` (the element method table and the
   document property table must carry `requestFullscreen`, `exitFullscreen`,
   `fullscreenElement`), `swiftforge-webapi/src/context.rs` (`WebState` holds the
   current element), and Escape in `swiftforge-page/src/interactive.rs`.
   The install side has no `fullscreen.rs` yet: make one by the pattern of the
   other `install/` modules and call it once from `install_globals` in
   `context/install.rs`.
   Test: `swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`.
2. **A granted notification on a renderer page** is not forwarded to the shell:
   the renderer's host leaves `deliver_notification` at its default. The
   in-process path still delivers it once.
3. **WebRTC** last: a data channel needs DTLS, SCTP and ICE, none of which
   exists.
   Test: `swiftforge-webapi/tests/webrtc.rs::a_data_channel_delivers_a_message_to_the_other_peer`.

## Traps

- The renderer is sandboxed (ADR 0010): it cannot open the camera, the position
  or a socket. The browser answers and passes back only what was granted.
- A denied request must never touch the device. Assert that, not just the error.
- A new `sf_*` call = `./scripts/build-engine.sh` regenerates the header, the
  lead commits it, and stream 08 writes the Swift wrapper.

## Commands

```sh
./scripts/build-engine.sh
cargo test -p swiftforge-renderer --test ffi_remote
cargo test -p swiftforge-ffi --test permissions
cargo test -p swiftforge-webapi --test geolocation --test notifications --test clipboard
```

## Done when

- Each test passes with a test handler, and a renderer page can be prompted.
- The header is regenerated with the change.
