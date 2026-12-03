# 0020 — `min-width` and `max-width` bound the used width

Status: accepted (2026-12-03).

## Context

`max-width` was clamped in one place (the end of `build_box`) and `min-width` was
ignored altogether. So a logo or a thumbnail with `min-width: 120px` collapsed to
its content, a `max-width: 50px` cap was lost as soon as the box was a flex
container (built by `build_flex`, which returns before that clamp), and neither
bound was consulted when a flex item was stretched, grown or shrunk.

## Decision

**The bounds live on the box** (`min_width`, `max_width`, defaults 0 and infinity),
next to the height bounds and for the same reason: they have to survive into the
positioning pass, where flex stretching happens.

**They are applied wherever the width is decided:**

- `build_box`, after the authored width and the intrinsic width — this replaces the
  old one-off `max-width` clamp;
- the end of `build_flex` and `build_table`;
- the column flex cross-axis stretch (an item stops at its ceiling);
- `flex-grow` (an item does not grow past its `max-width`) and `flex-shrink` (it
  does not shrink below its `min-width`, and the overflow stays visible).

`min-width` wins over a lower `max-width`, as CSS specifies. Percentages resolve
against the available width, which is what `width` already does.

## Consequences

- Tests: `swiftforge-layout/tests/min_max_width.rs` (7 — a floor grows an authored
  width, a ceiling caps one, the floor beats a lower ceiling, a column flex item
  stops at its `max-width`, `flex-shrink` stops at `min-width` while the other item
  takes the rest of the shrink, `flex-grow` stops at `max-width`, and a table
  respects `min-width`) and `swiftforge-page/tests/min_max_width.rs` (3 — 120
  columns painted for a floor, 50 for a ceiling, 70 for a capped stretched column
  item).
- A `max-width` on a flex container now takes effect: before, the flex builder
  returned before the clamp and the cap was silently dropped.

## Limits

- Text boxes (`BoxKind::Text`, the internal line containers) return from
  `build_box` before the bounds are applied; only author boxes are clamped. That is
  invisible in practice, since text boxes are never styled — the block around them
  carries the width.
- **Content is not re-laid-out** when a ceiling narrows a box: text laid out at the
  wider size overflows instead of rewrapping.
- `min-width: min-content`/`max-content`/`fit-content` and `auto` (the automatic
  minimum size of a flex item) are not modelled: `auto` is treated as 0, so a flex
  item can still be shrunk below its content width.
- No `box-sizing: border-box` interaction: bounds apply to the content box, like
  `width`.
