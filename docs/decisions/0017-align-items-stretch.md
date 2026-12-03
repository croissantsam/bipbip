# 0017 — `align-items: stretch` fills the line's height

Status: accepted (2026-12-03).

## Context

In a row flex container, `align-items` only decided where an item sat on the cross
axis (`flex-start`, `center`, `flex-end`); the default `stretch` was treated like
`flex-start`, so it did not stretch anything. Two consequences were visible on
every card row: an item shorter than its row showed its background cut off at its
content height, and a bordered or shadowed card did not line up with its
neighbours. The column branch has stretched widths for a while; heights never were.

The engine has no per-item "cross size is auto" flag — a box's height is whatever
`build_box` computed from `height` or its content, and layout does not keep track of
which. So there is no faithful way to know whether an item's height was authored.

## Decision

**Stretch grows, never shrinks.** When the container's `align-items` is `0`
(stretch, the default) each item on a line grows to the line's inner height
(`line height − margins − padding − border`), but only if that is larger than its
current height. An item with an authored taller height is left alone, and it is
what makes the line tall.

This mirrors what the column branch already does for widths, and it is what CSS
looks like in practice: a fixed-height item taller than its siblings is not
squashed, and items that do not author a height are exactly as tall as their line.

The stretch runs per line, so each wrapped line fills to its own height, and it
happens before `cross_free` is computed — a stretched item has no cross-axis free
space left, so `flex-start`/`center`/`flex-end` positioning is unaffected
elsewhere.

## Consequences

- Tests: `swiftforge-layout/tests/align_items_stretch.rs` (6 — the short item
  grows to its 40px line and both start at the same top; `flex-start` and `center`
  do not stretch, `center` offsets by 10px; a 70px item keeps its height and the
  40px one grows; in a wrapped container each line stretches to its own height;
  the container stays one 40px line) and
  `swiftforge-page/tests/align_items_stretch.rs` (2 — the 20px item's own
  background is painted over 40 rows, matching the tall item's rows, and with
  `flex-start` it paints 20).
- Stretching is a paint-time geometry change: a stretched box's own children stay
  at its top, exactly as in CSS (a stretched card does not centre its content).

## Limits

- **Authored heights are not distinguished from content heights.** An item with
  `height: 20px` inside a 40px line is stretched — CSS would leave it at 20. The
  heuristic is "grow to the line", which is right for the common case (items with
  no height) and wrong for the deliberate small one.
- **`align-self` is not implemented**, so an item cannot opt out of the container's
  `align-items`; the only way to keep a height is to make it taller than the line.
- **Stretch does not re-layout the item's contents**: a nested flex or grid inside
  a stretched item keeps the size it was built with, so a `height: 100%` inside it
  resolves against the pre-stretch height.
- An item's `min-height`/`max-height` are not consulted when stretching.
- Column containers still stretch widths only; their heights come from their
  content (no `align-items: stretch` on the main axis, which is correct, but
  `align-self`/`align-items` on a column's cross axis — the width — is unchanged).
