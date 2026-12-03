# 0018 — `align-self` lets one item override its container

Status: accepted (2026-12-03).

## Context

`align-items` is a container's decision for all its items, but the two cases that
matter most on real pages are per-item: a badge or a button that must **stay its
own height** in a row of stretched cards, and a card that must **fill** a row whose
container packs everything at the top. Without `align-self`, the only escape was to
make a height larger than the line (which then changed the line for everyone) —
and `align-items: stretch` had no opt-out at all.

Layout also has no way to tell an authored height from a content height, so the
"grow to the line" rule of the previous step over-stretches an item that authoring
deliberately kept small. `align-self: flex-start` is the CSS answer to that, and it
needs no new information from the builder.

## Decision

**`align-self` is parsed per item into `Option<u8>`**, with `None` for `auto` (and
for anything unrecognised): 0 stretch, 1 start, 2 center, 3 end — the same encoding
as `align-items`.

**The positioning pass resolves it per item.** Both flex directions take
`let align = child.align_self.unwrap_or(ai)` and use that value for the cross-axis
stretch *and* the cross-axis offset, so a single item can opt out of a stretching
container or into a packing one, in a row (height) or a column (width).

## Consequences

- Tests: `swiftforge-layout/tests/align_self.rs` (6 — `flex-start` keeps the 20px
  item at 20px at the top of a 40px line; `flex-end` keeps 20 and sits 20px lower;
  `center` keeps 20 and sits 10px lower; `stretch` fills the line in a
  `flex-start` container; `auto` follows the container; a column honours
  `flex-end` by leaving the item 30px wide at the right of a 200px container) and
  `swiftforge-page/tests/align_self.rs` (2 — the opted-out item's background covers
  20 rows, the opted-in one 40).
- The known over-stretch of an authored `height` now has a CSS-correct escape
  hatch, which is the practical fix for that limit.

## Limits

- **`align-self: baseline`** is not implemented (there is no baseline machinery in
  flex layout); it falls back to the container's `align-items`.
- The value only affects flex items. An `align-self` on a grid item is ignored —
  grid has its own alignment model, not yet implemented.
- `align-self` does not change the line's height: an item that overflows by being
  taller keeps overflowing, exactly as before.
- Like `align-items: stretch`, stretching from `align-self` does not re-layout the
  item's contents, so a percentage height inside it resolves against the
  pre-stretch size.
