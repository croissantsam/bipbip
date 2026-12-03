# 0021 — `box-sizing: border-box` measures sizes from the border box

Status: accepted (2026-12-03).

## Context

Every length the engine resolved was a content-box length: `width`, `height`,
`min-*` and `max-*` added the box's padding and border on top. Pages written
with `box-sizing: border-box` — the almost universal `* { box-sizing: border-box }`
reset, and every component that sizes a card to its total width — therefore laid
their boxes out too wide or too tall by exactly the padding and border, an error
that grows with the number of nested boxes.

## Decision

The engine detects `box-sizing` once per box (in `build_box`, so blocks, flex
containers and tables all see it) and **subtracts the box's own horizontal or
vertical edges from every authored length**, clamping at 0:

- `width` and `height`;
- `min-width`, `max-width`, `min-height`, `max-height`;
- the same for a flex container's authored width/height (`build_flex`) and for a
  table cell's column width (`cell_width`, where the border box is the column).

So the authored length is the border box, and the layout keeps content-box lengths
internally, exactly as it did before. That way every downstream computation — line
breaking, intrinsic widths, the `min`/`max` clamps from decisions 0019 and 0020 —
keeps working unchanged.

The default stays `content-box`, as CSS says: no reset, nothing to change for the
existing tests.

## Consequences

- Tests: `swiftforge-layout/tests/box_sizing.rs` (6 — the border box of a 100px
  box with padding and border is 100 while its content is 70, the content box
  default adds the edges instead, the height version, a border-box `min-width`
  includes the padding, a border-box flex container keeps 180 of content in 200 and
  its item starts at the content origin, and a border-box table cell's column is the
  authored 100) and `swiftforge-page/tests/box_sizing.rs` (3 — 180 columns of
  background starting at x = 10 between two border bands, 200 for the content-box
  default, and the padding painted as part of the box).

## Limits

- `padding: 10px` used as the box's own padding is what gets subtracted; **the
  border-box rule is applied to every element**, including the root, as CSS does.
- A percentage length in `width`/`min-*` resolves against the available width of
  the parent's **content** box, not its border box, so a percentage inside a
  border-box parent is slightly too large — a rare combination (`width: 50%` plus
  `padding` on the same box is what most pages write, and is correct).
- `box-sizing` does not affect `border`, `padding` or `margin` themselves, nor
  `outline`, which is still not painted.
- No `box-sizing: content-box` explicit reset test; it is the default path.
