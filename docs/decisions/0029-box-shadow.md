# 0029 — `box-shadow` paints a soft silhouette behind the box

Status: accepted (2026-12-04).

## Context

Nothing in the engine could paint `box-shadow`: cards, popovers, buttons and avatars all
came out flat, and it was the last common property missing from anything that looks like
a component library. The geometry it needs — a rounded rect, its antialiased edges, a
clip — was already there from decisions 0026–0028, so the shadow is the same shape at a
different size, blurred.

## Decision

**Parse.** `box-shadow` is read from the cascade as a raw string and split on the commas
that are not inside parentheses, then on whitespace that is not inside parentheses (so
`rgba(0, 0, 0, .2)` stays one token). Each layer is `dx dy [blur] [spread] [color]` in
px; the two offsets are required, `blur` defaults to 0 and `spread` to 0, and a missing
color is `currentColor`. A layer with fewer than two lengths is dropped, as CSS says.
`inset` layers are dropped too (see limits). Layers are kept in source order on
`LayoutBox.shadows`.

**Paint order.** A shadow paints *before* its box's background, because it is behind it,
and the last layer listed is painted first — `emit_self` walks `shadows.iter().rev()`.

**Coverage.** The shadow's silhouette is the border box, grown by `spread` on every side
and moved by `(dx, dy)`. Two cases:

- **No blur**: `rounded_coverage` of the silhouette, the same 4×4-supersampled measure
  the background uses, so its corners are as smooth as the box's.
- **Blur**: `clamp(0.5 − d / blur, 0, 1)` where `d` is the *signed distance* from the
  pixel centre to the silhouette's edge (negative inside). That is coverage 1 half a
  blur inside the edge, 0.5 on it and 0 half a blur outside: a linear stand-in for a
  gaussian of sigma `blur / 2`, which is what CSS's blur radius means. Only the band
  within `blur / 2` of the silhouette is visited.

The silhouette's corner radius is `border-radius + spread` **when the box is round**: a
square box's shadow keeps square corners (a first version added the spread to a radius of
0 and rounded every square shadow, which the pixel tests caught: 14314 instead of 14400).

**Color.** `Value::ColorA` carries its RGB already composited over white, which is right
for an opaque consumer and wrong for a shadow blended with its own alpha:
`rgba(0, 0, 0, .2)` would paint 20 % of `#ccc` instead of 20 % of black. `straight_rgba`
takes the white back out (`(c − 255(1 − a)) / a`) so the shadow blends with its real
color. Borders still use the composited value; that is decision 0028's limit, unchanged
here.

**Clipping.** A shadow is clipped by the boxes that clip the box (`overflow: hidden` on
an ancestor) through the existing per-op `Clip`, and it is *not* clipped by the box's own
`overflow` — the same rule as the background.

## Consequences

- Tests: `swiftforge-layout/tests/box_shadow.rs` (4 — offsets/blur/spread/alpha; layers
  split only on top-level commas including a `rgba()` color; a missing color is
  `currentColor`; `none`, a single offset and `inset` are dropped while an outer layer in
  the same list survives) and `swiftforge-page/tests/box_shadow.rs` (6 — `spread: 10px`
  paints exactly 120² = 14400 solid pixels centred on the box; `20px 10px` moves the
  bounding box to (120, 110) with exactly 100² painted; a 20px blur is the ramp 0.275 /
  0.475 / 0.725 at 4.5px outside, 0.5px outside and 4.5px inside, keeps the area within
  2 % and blends more than 2000 pixels; `border-radius: 50px` paints a circle of 7854 px;
  a blue background covers the shadow inside the box and leaves the 10px ring; and an
  ancestor's `overflow: hidden` holds a 50px shadow down to the 100×100 clip).
- The painted area of a shadow layer is no longer its box: `paint_bounds` inflates it by
  `spread + blur / 2 + 1`, and `paint_shift` knows how to move a shadow, so the
  incremental renderer's damage rects stay correct.
- `content_bottom` counts a shadow's offset, spread and blur, so a shadow below the fold
  is reachable by scrolling.

## Limits

- ~~`inset` shadows are not modelled~~ — implemented by decision 0030, which reuses the
  padding box and the same signed distance mirrored.
- **Multiple layers are not merged**: each is a separate pass over its own band; a page
  with many blurred cards pays for each blur independently.
- **The blur is a linear ramp, not a gaussian**: no sigma, no spread of the ramp for very
  large radii, and no `blur(0)` = hard edge difference beyond one pixel. It is smooth and
  symmetric but not Skia-identical.
- **No `box-shadow` on text runs or images**: only boxes with a `LayoutBox` get one.
- **Animation**: there is no transition engine, so a shadow can be restyled but not
  eased.
- The shell does not draw shadows itself: they are part of the page image produced by
  `render_without_text`, so no ABI change was needed.
