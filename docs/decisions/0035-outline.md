# 0035 — `outline`: a ring outside the box that takes no space

Status: accepted (2026-12-04).

## Context

Nothing painted `outline`. Engines that fake it with a border would get the two properties
that matter wrong: an outline is drawn **outside the border box** and it **takes no space**
— it changes neither the box's size nor its siblings' positions, and `overflow: hidden` on
the box does not clip it. `outline-style` also defaults to `none`, so `outline-width` alone
must paint nothing.

The border machinery from 0031–0034 already draws exactly the shape an outline needs: a
band between an outer rect and the same rect inset by its width, masked into dashes by side,
with per-side colors, and antialiased by `rounded_coverage`.

## Decision

**An outline is a border ring on the inflated rect.** `resolve_outline` resolves
`outline-style`, `outline-width` and `outline-color` (longhands first, then the `outline`
shorthand, using the same `shorthand_style`/`shorthand_width`/`shorthand_color` helpers the
border uses), and the display list emits one `Paint::BorderRect` whose rect is the border box
grown by the width on every side, with all four widths equal to it, `border_radius: 0`, the
same color on all four sides and the resolved style on all four. No new paint op, no new
renderer path: the ring, its dashes, its joins and its antialiasing are the ones already
tested.

Three properties follow from where the op is pushed in `emit_self`:

- **No space**: the outline is emitted after the border, from `border_rect()` enlarged — the
  layout has already finished and nothing reads `outline_width` while placing boxes.
- **Not clipped by its own overflow**: the item carries the **parent's** clip, because the
  box's own `overflow` clip only reaches `child_clip`, which is what its descendants get.
- **Above the border, below later siblings**: it is the last op of the box's own layer, so a
  following sibling paints over it, as in CSS.

Longhands beat the `outline` shorthand whatever the source order, as they do for a border side
(0032): `outline: none` therefore cannot cancel an `outline-style` longhand.

`outline-style: none` or `hidden`, and a width of 0, resolve to "no outline" (`outline_color`
is `None`, `outline_width` 0), so the display list gains no op at all.

## Consequences

- A `100 × 50` box at `(20, 20)` with `outline: 4px solid #00ff00` paints a `4px` band on a
  `108 × 58` rect at `(16, 16)`: `108×58 − 100×50 = 1264` pixels, none of them inside the
  box, and its sibling still starts at the border box's bottom (`y = 70`).
- Tests: `swiftforge-display/tests/outline.rs` (3 — the ring is the box inflated by its
  width with the outline's color, style and square corners while the box itself keeps its
  rect; a 20px outline moves nothing, neither the box nor the next sibling; `outline-width`
  alone and `outline: 5px` paint nothing while the longhands resolve a dashed blue ring and
  a colorless `outline: 5px solid` takes `currentColor`) and
  `swiftforge-page/tests/outline.rs` (3 — exactly 1264 green pixels with the ring's four
  bands read at chosen coordinates; `overflow: hidden` cuts the 300×300 child at the box
  while the ring stays whole; the sibling starts at `y = 70` and paints over the ring's
  bottom band).
- `border-radius` did not round the ring at first (it was square-cornered); 0037 makes the
  outline follow the box's curve.
- `outline` on a table row is cleared with the rest of the synthetic row box, like its
  border.

## Limits

- **`outline-offset` is not read here**: the ring starts at the border box's edge. 0036 adds it.
- **`outline: auto` paints nothing** (`auto` is not one of the line styles we know), so a UA
  focus ring written that way has no outline. A `solid`/`dashed`/`dotted` focus ring works.
- **A width is required.** `outline: solid` and `outline-width: 3px` with a style but no
  length give width 0, where CSS would use `medium` (3px). This is the same choice as the
  per-side border shorthand (0032), and `outline: 2px solid red` — the form anyone writes —
  resolves normally.
- `double`, `groove`, `ridge`, `inset` and `outset` are painted as solid lines, as for a
  border (0031).
- The outline is part of the box's paint layer, so it does not take part in stacking the way
  a browser's outline layer does: a later sibling paints over it, which is what a browser
  does too, but a positioned descendant is not lifted above it.
- `content_bottom` (the scrollable height) counts the outline rect, because the op is a
  `BorderRect`; a browser's outlines do not extend the scrollable area. The difference is at
  most the outline width at the very bottom of the document.
- A ring shorter than two dashes is painted solid: the fit is
  `floor((perimeter + dash) / (2 · dash))`, over the ring's whole path because an outline's sides
  always agree (0038, 0039), and a count of 1 falls back to one dash covering all of it (pinned by
  `swiftforge-render/tests/border_stroke.rs::a_ring_too_short_for_two_dashes_is_solid`, a
  `10 × 10` box with a `10px` dashed border). A `10px` dotted ring of `40px` is therefore a solid
  line, where a browser would show a single dot.
