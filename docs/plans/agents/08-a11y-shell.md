# Stream 08 — accessibility and the browser product (plan step 14 a11y, step 15)

Mission: make the browser usable every day and readable by VoiceOver: an
accessibility tree, the shell views Chrome has, and the tooling that proves it.

Own: new `rust/crates/swiftforge-page/src/a11y.rs`, new
`swiftforge-page/tests/{a11y,devtools,print,reader_mode}.rs`,
new `swiftforge-webapi/src/extensions*`, `macos/SwiftForgeAppTests/**`,
`macos/Shell/BrowserViewController.swift` and new `macos/Shell/*` files.

Do not touch: the engine crates owned by other streams, `swiftforge-ffi`
(stream 07 this round).

## Work, in this order

1. **Accessibility tree** from layout + roles: role, name, state, frame.
   This is already named in step 7b; finish it here.
   Tests: `swiftforge-page/tests/a11y.rs::a_button_exposes_its_role_its_name_and_its_frame`,
   `a_live_region_announces_its_change`.
2. **VoiceOver through `NSAccessibility`**, on the FFI model; Swift test
   `macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`.
3. **Shell views, in order:** history → find in page → downloads → zoom → dev
   tools (DOM tree, console, display list).
   Tests: `HistoryStoreTests.swift::testAHistoryListsAPageOnceWithItsLastVisit`,
   `swiftforge-page/tests/find_in_page.rs::find_highlights_every_match_and_wraps`,
   `macos/SwiftForgeAppTests/DownloadsTests.swift::testADownloadStartsAndReportsProgress`,
   `swiftforge-page/tests/zoom.rs::a_zoomed_page_lays_out_at_the_new_viewport_width`,
   `swiftforge-page/tests/devtools.rs::the_dom_snapshot_lists_nodes_in_tree_order`.
4. **Extensions** (after the dev tools surface exists).
   Test: `swiftforge-webapi/tests/extensions.rs::a_content_script_sees_only_the_document_it_declares`.
5. **Print to PDF, reader mode.**
   Tests: `swiftforge-page/tests/print.rs::a_printed_page_becomes_a_pdf_with_its_heading_text`,
   `testABookmarkChangedOnOneDeviceArrivesOnTheOther` for sync (shell side only;
   the sync service itself is a later decision — say so).
   `reader_mode.rs::reader_mode_keeps_the_article_text_and_drops_the_menu`.

## Traps

- The a11y tree comes from layout geometry, not from the DOM alone: a hidden box
  is not exposed.
- A new engine call needs `sf_*` + header + Swift wrapper. Stream 07 holds the
  FFI this round: ask, do not edit.
- Do not add a second window controller. The shell has one
  (`BrowserViewController`); new views attach to it.

## Commands

```sh
cargo test -p swiftforge-page --test a11y
xcodebuild test -project macos/SwiftForge.xcodeproj -scheme SwiftForge
./scripts/build-app.sh
```

## Done when

- The engine tests pass and the Swift tests pass without launching the UI.
- The app still launches; report the window title you saw, or say you could not
  launch it.
