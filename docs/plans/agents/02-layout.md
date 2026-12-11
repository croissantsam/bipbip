# Stream 02 — layout conformance (plan step 8 layout half, step 14 layout part)

Mission: give a page the boxes and the writing directions it assumes: real
scroll containers, columns, logical properties, bidi and vertical text.

Own: `rust/crates/swiftforge-layout/**`, `rust/crates/swiftforge-display/**`,
`docs/standards/layout.md`, `swiftforge-page/src/{interactive,scroll}.rs`, new
files under `swiftforge-page/src/`, and
`swiftforge-page/tests/{scroll_containers,multicol,bidi,writing_modes,hyphenation}.rs`.

Do not touch: `swiftforge-css` (stream 01), `swiftforge-js`, `swiftforge-text`
(report the API you need; no owner is named yet), the FFI, the shell.

## Status on 2026-12-10 — done

| Item | Test |
|---|---|
| Scroll containers: `overflow: auto/scroll` scrolls the box's own clipped content, the page does not move, the offset clamps, a click lands on what is on screen | `swiftforge-page/tests/scroll_containers.rs::a_short_box_scrolls_only_its_own_overflow`, `the_offset_stops_at_the_boxs_own_extent`, `a_point_outside_the_container_scrolls_nothing`, `a_click_after_a_scroll_lands_on_what_is_on_screen` |
| One wheel routing rule: over a container it scrolls that container, at its end it scrolls the page | `scroll_containers.rs::a_wheel_over_a_container_scrolls_only_the_container`, `a_wheel_at_the_end_of_a_container_scrolls_the_page` |
| Multi-column: a long paragraph splits into balanced columns, `column-width` chooses the count | `swiftforge-page/tests/multicol.rs::a_long_paragraph_splits_into_two_balanced_columns`, `one_column_keeps_the_paragraph_its_full_height`, `column_width_chooses_the_count_the_box_has_room_for`; `swiftforge-layout/tests/multicol.rs` (4 tests) |
| Logical properties (in the tree before this round) | `swiftforge-layout/tests/logical_properties.rs` (7 tests) |
| `grid-template-areas`/`grid-area`, explicit rows, `minmax()` | `tests/grid_areas.rs` (2), `tests/grid_rows.rs` (2), `tests/grid_minmax.rs` (2) |

Two fixes came with it: a child overflowing a clipped box no longer wins a click
outside it, and a clipped overflow no longer grows the document's scroll range.

## Work, in this order

1. **Bidi, vertical writing, hyphenation — blocked on `swiftforge-text`.** The
   three calls needed are a run reordering (`reorder_runs(&mut [Run],
   base_direction)`), a vertical line-box mode, and a break-opportunity call.
   The lead must name an owner for the shaper before this starts; nothing was
   written rather than a private reordering pass.
2. **Grid and tables**: `grid-auto-flow`, `grid-column` start lines, `minmax()`
   in row tracks and subgrid. One test each in `swiftforge-layout`.
3. **Paint the new pseudo boxes** from stream 01: `::first-line`,
   `::first-letter`, `::selection` and `::marker` are cascaded but not painted.
4. **`float`** stays out of scope until 1–3 are done.

## Commands

```sh
cargo test -p swiftforge-layout
cargo test -p swiftforge-page
```

## Done when

- A test passes by layout + paint, not by asserting a struct field.
- `docs/standards/layout.md` rows carry the test names.
- Every touched file is inside the file limit (`docs/engineering/rust-guidelines.md`);
  `interactive.rs` is 3189 today, so it
  may shrink but must not grow.
