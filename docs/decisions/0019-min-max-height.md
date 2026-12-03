# 0019 — `min-height` and `max-height` bound the used height

Status: accepted (2026-12-03).

## Context

The engine resolved `height` and `max-width` but not `min-height`/`max-height`, so
every page that reserves a slot for a widget, a banner or an image placeholder
(`min-height: 200px`) laid it out at zero, and nothing could cap an oversized hero.
After `align-items: stretch` became the default, an item could also be stretched
past a height the author had deliberately capped.

A box's height comes from four different places — an authored `height`, the flow
content of a block, the lines of a flex container, the rows of a table — so a single
clamp in one of them would have left the others wrong.

## Decision

**The bounds are stored on the box** (`min_height`, `max_height`, defaulting to 0 and
infinity) because they must survive into the positioning pass, where stretching
happens.

**They are applied wherever the height is decided:**

- `build_box` after the content/`height` resolution, which covers blocks, text,
  images, frames and form controls;
- the end of `build_flex`, after the cross size and any authored height;
- the end of `build_table`, after the rows;
- the positioning pass for a wrapping flex container, after it grows to its lines;
- the flex cross-axis stretch, so an item stops at its ceiling and never starts
  below its floor.

`min-height` wins when the two cross, as CSS specifies. A percentage resolves
against `0` (the same limitation `height` already has, since the containing block's
height is not known at build time).

## Consequences

- Tests: `swiftforge-layout/tests/min_max_height.rs` (9 — a floor grows an authored
  height and an empty box, a ceiling caps an authored height and a text block,
  `min-height` beats a lower `max-height`, the grown box pushes the next one down, a
  stretched flex item stops at its ceiling while the tall sibling is untouched, a
  floor beats a line's stretch and the line grows with it, and a table respects
  `min-height`) and `swiftforge-page/tests/min_max_height.rs` (3 — 80 rows painted
  for a floor, 30 for a ceiling, and 30 for a capped stretched flex item).

## Limits

- **`min-width`/`max-height` interplay with `width` is partial:** `max-width` was
  already applied, but `min-width` is still ignored.
- A percentage `min-height`/`max-height` resolves to 0/auto, since the containing
  block's height is unknown at build time.
- **Content is not re-laid-out** when a ceiling clips the box: text taller than
  `max-height` overflows visually instead of being clipped, and a flex container's
  lines do not re-flow around the new height.
- `min-height: fit-content`/`max-content` and `min-height: auto` (the flex/grid
  automatic minimum size) are not modelled: `auto` is treated as 0.
