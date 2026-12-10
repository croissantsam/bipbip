# Stream 07 — device, permissions and real time (plan step 12)

Mission: let a page ask for the camera, a position, a notification or the
clipboard — through a prompt the user answers, never on its own.

Own: new `swiftforge-webapi/src/{permissions,geolocation,notifications,clipboard,webrtc}*`,
`rust/crates/swiftforge-page/src/permissions.rs`,
`rust/crates/swiftforge-ffi/**` **for this round**,
new `macos/Shell/PermissionPrompt.swift`, and new tests under
`swiftforge-webapi/tests/` and `swiftforge-page/tests/`.

Do not touch: `macos/Shell/BrowserViewController.swift` (stream 08), the
engine crates owned by other streams.

## Work, in this order

1. **The permission path, end to end.** A new pair:
   `sf_page_set_permission_handler`, `sf_page_resolve_permission`; regenerate the
   header with `./scripts/build-engine.sh`; add the Swift wrapper in
   `EngineBridge.swift` (a 3-line call is fine here; stream 08 owns the rest of
   that file — say so in your report).
   Test: `swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`.
2. **Geolocation** through that path.
   Test: `swiftforge-webapi/tests/geolocation.rs::a_granted_position_request_reports_the_host_position`.
3. **Notifications**, one prompt, one delivery.
   Test: `swiftforge-webapi/tests/notifications.rs::a_granted_notification_reaches_the_shell_once`.
4. **Clipboard** read/write behind the same prompt.
   Test: `swiftforge-webapi/tests/clipboard.rs::text_written_by_the_page_reads_back_from_the_host_clipboard`.
5. **Fullscreen** (no permission, but the same shell routing).
   Test: `swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`.
6. **WebRTC** last: two peers on loopback, one data channel message.
   Test: `swiftforge-webapi/tests/webrtc.rs::a_data_channel_delivers_a_message_to_the_other_peer`.

## Traps

- The renderer is sandboxed (ADR 0010): it cannot open the camera, the position
  or a socket. The browser answers and passes back only what was granted.
- A denied request must never touch the device. Assert that, not just the error.
- A new `sf_*` call = header regenerated + committed + Swift wrapper. The build
  writes `swiftforge_ffi.h`; do not hand-edit it.

## Commands

```sh
./scripts/build-engine.sh
cargo test -p swiftforge-page --test permissions
cargo test -p swiftforge-webapi --test geolocation
./scripts/build-app.sh     # the prompt must still launch the app
```

## Done when

- Each test passes with a test handler, and the app builds with the prompt wired.
- The header is regenerated and committed with the change.
