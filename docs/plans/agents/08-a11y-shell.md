# Stream 08 — accessibility and the browser product (plan step 14 a11y, step 15)

Mission: make the browser usable every day and readable by VoiceOver: an
accessibility tree, the shell views Chrome has, and the tooling that proves it.

Own: `swiftforge-page/src/{a11y,find,print}.rs`,
`swiftforge-page/tests/{a11y,devtools,print,reader_mode,find_in_page,zoom}.rs`,
new `swiftforge-webapi/src/extensions*`, `macos/Shell/**`,
`macos/Shared/**`, `macos/SwiftForgeAppTests/**`.

Do not touch: `rust/crates/swiftforge-ffi/**` and `swiftforge-ipc/**` (stream
07), `swiftforge-page/src/{interactive,scroll}.rs` (stream 02), the engine crates
owned by other streams.

## Status on 2026-12-10 — done

| Item | Test |
|---|---|
| Accessibility tree from layout; the tree as JSON | `swiftforge-page/tests/a11y.rs::a_button_exposes_its_role_its_name_and_its_frame`, `a_live_region_announces_its_change`, `the_tree_serializes_the_roles_the_names_and_the_frames` |
| The shell exposes it: `AXWebArea` children, role → `NSAccessibility` tag, and the frames follow the scroll | `macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`, `testAFoldedInlineBoxKeepsItsAncestorsFrameAndItsOwnRole`, `testTheFrameFollowsTheScrollOffset` |
| Find in page, the find bar (⌘F/⌘G/⇧⌘G), highlight and scroll-to-match | `tests/find_in_page.rs` (4), `macos/SwiftForgeAppTests/FindBarTests.swift` (7) |
| Print: one page, many pages, the size the page gave a run | `tests/print.rs::a_printed_page_becomes_a_pdf_with_its_heading_text`, `a_tall_page_prints_on_as_many_pages_as_its_content_needs`, `a_short_page_stays_one_page`, `a_printed_run_keeps_the_size_the_page_gave_it` |
| History and downloads sheets | `HistoryViewTests.swift` (4), `DownloadsViewTests.swift` (4) |
| Dev-tools DOM snapshot, reader mode, zoom | `tests/devtools.rs::the_dom_snapshot_lists_nodes_in_tree_order`, `tests/reader_mode.rs::reader_mode_keeps_the_article_text_and_drops_the_menu`, `tests/zoom.rs::a_zoomed_page_lays_out_at_the_new_viewport_width` |

The C calls behind this (`sf_page_accessibility_json`, `sf_page_find_json`,
`sf_string_free`, `sf_page_download`) landed on 2026-12-10. A parent's accessible
name no longer speaks the text of a `display: none` child. The shell is split
into `BrowserViewController` (894) + `+Chrome` (515) + `+Input`.

## Work, in this order

1. **The rest of dev tools**: console and network panels, and a display-list
   view. The console needs the page's console lines through a new `sf_*` call,
   so ask stream 07 for it in your report. The DOM panel exists.
2. **Extensions**: `swiftforge-webapi/src/extensions*.rs` needs a content-script
   world of its own — a design decision before code.
   Test: `swiftforge-webapi/tests/extensions.rs::a_content_script_sees_only_the_document_it_declares`.
3. **VoiceOver driven by a test, and Tab focus order** with a focus ring. The
   tree reaches the view; nothing reads it back, and Tab order does not exist.
4. **Print's remaining limits**: the run's own font family (Helvetica only) and
   characters outside Latin-1 (they print `?`). Both need an embedded face, so
   they are one job with the web-font work in stream 01.
5. **A download holds the engine while it runs** (the bridge path is
   synchronous); it runs on a background queue, so an engine call waits behind
   it. A parallel download needs a new engine path.
6. **Sync**: shell side only, and only after the lead accepts a design. The
   planned test name `testABookmarkChangedOnOneDeviceArrivesOnTheOther` does not
   exist in the tree; nothing claims it does.

## Traps

- The a11y tree comes from layout geometry, not from the DOM alone: a hidden box
  is not exposed, and neither is its text.
- A new engine call needs `sf_*` + header + Swift wrapper. The FFI is stream
  07's: ask, do not edit.
- Do not add a second window controller; new views attach to the one shell.

## Commands

```sh
cargo test -p swiftforge-page --test a11y --test find_in_page --test print
xcodebuild test -project macos/SwiftForge.xcodeproj -scheme SwiftForge
./scripts/build-app.sh
```

## Done when

- The engine tests and the Swift tests pass without launching the UI.
- The app still builds; report the window title you saw, or say you could not
  launch it.
- Every touched file is inside the file limit (`docs/engineering/rust-guidelines.md`).
