# Stream 02 — layout conformance (plan step 8 layout half, step 14 layout part)

Mission: give a page the boxes and the writing directions it assumes: real
scroll containers, columns, logical properties, bidi and vertical text.

Own: `rust/crates/swiftforge-layout/**`, `rust/crates/swiftforge-display/**`,
`docs/standards/layout.md`, and these **new** files:
`swiftforge-page/tests/{scroll_containers,multicol,bidi,writing_modes,hyphenation}.rs`.

Do not touch: `swiftforge-css` (stream 01), `swiftforge-js` (stream 03),
`swiftforge-text` (stream 03 for Intl; ask before changing its API), the FFI,
the shell.

## Work, in this order

1. **Scroll containers.** `overflow: auto`/`scroll` makes the box scroll its own
   content; the page does not move.
   Test: `swiftforge-page/tests/scroll_containers.rs::a_short_box_scrolls_only_its_own_overflow`.
2. **Multi-column.** A long paragraph splits into balanced columns.
   Test: `swiftforge-page/tests/multicol.rs::a_long_paragraph_splits_into_two_balanced_columns`.
3. **Logical properties.** `inline-size`/`block-size`/`inset-inline-*` map onto
   the physical sides for a horizontal mode.
   Test: `swiftforge-layout/tests/logical_properties.rs::inline_size_becomes_width_in_a_horizontal_writing_mode`.
4. **Bidi.** A Hebrew or Arabic run sits right-to-left inside an English line.
   Test: `swiftforge-layout/tests/bidi.rs::a_hebrew_run_sits_right_to_left_inside_its_line`.
5. **Vertical writing.** A `vertical-rl` line stacks characters downwards.
   Test: `swiftforge-layout/tests/writing_modes.rs::a_vertical_rl_line_stacks_downwards`.
6. **Hyphenation** only after 1–5: a word breaks at its language point.
   Test: `swiftforge-layout/tests/hyphenation.rs::a_word_breaks_at_its_language_hyphenation_point`.

## Traps

- Scroll containers change hit-testing and the damage path
  (`InteractivePage::last_damage`). Reuse the existing frame copy; do not add a
  second scroll model.
- Bidi and vertical text must go through the text shaper
  (`swiftforge-text`, ADR 0011), not a private reordering pass.
- A sticky or fixed box already disables the pixel copy. A scroll container may
  need a new flag of its own: name it and test it.

## Commands

```sh
cargo test -p swiftforge-layout
cargo test -p swiftforge-page
cargo test --workspace --no-fail-fast
```

## Done when

- The six tests pass by layout + paint, not by asserting a struct field.
- `docs/standards/layout.md` rows carry the test names; `float` and
  "Margin collapsing" stay out of scope for this stream.
- Every touched file is under 1000 lines.
