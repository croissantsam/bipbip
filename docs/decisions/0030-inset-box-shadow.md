# 0030 — `inset` box-shadow is the same silhouette, cast inwards

Status: accepted (2026-12-04).

## Context

Decision 0029 painted outer shadows and parsed past `inset` layers, which is the layer
that gives a well, a pressed button or a text field its depth. The geometry it needs is
the outer one inverted, and the padding box was already the box `overflow: hidden` uses
as a clip, so no new concept was needed.

## Decision

**Parse.** `Shadow.inset` is set when the layer's tokens contain `inset`, wherever it
sits — the grammar allows `inset 0 0 4px #000` and `0 0 4px #000 inset`, and CSS treats
the keyword as one of the layer's components, not a length. It is filtered out of the
token list before the lengths and the color are read.

**Where it paints.** An inset shadow paints *after* the background and its gradient
layers and *before* the border ring (CSS Backgrounds rules: background, inner shadow,
border), so `emit_self` now emits two groups: the outer layers before the background,
the inset ones between the gradients and the border. Both keep source order, last layer
first.

**Geometry.** The op's rect is the **padding box**, and its radius is the inner radius
`border-radius − max(border widths)`: a border-adjacent shadow has to stop where the
border starts. So a 10px border with a 10px inset ring paints 100² − 80² inside the
100px padding box and never touches the border — the pixels below it are the border.

**Coverage.** The shape that casts the shadow is the padding box **shrunk** by `spread`
(a positive spread reaches further in, the mirror of the outer case where it grows the
silhouette) and moved by the offset. What paints is `1 − coverage(shape)` inside the
padding box:

- **No blur**: `1 − rounded_coverage(shape)`, so a `spread: 10px` ring is exactly the
  band between the padding box and the shape.
- **Blur**: `clamp(0.5 + d / blur, 0, 1)` on the same signed distance `d`, mirrored: 0.5
  on the shape's edge, 1 outside it, 0 half a blur inside it. The pixel at the very edge
  of the padding box therefore paints at 0.475 for a 20px blur (0.5 minus the half pixel
  from the pixel centre) and the shadow fades inwards, which is what an inner shadow
  should do.
- All of it is multiplied by the padding box's own coverage, which bounds the shadow at
  the rounded inner corners, and by the clip.

A spread wide enough to swallow the padding box leaves nothing unshadowed, so the whole
box paints — the degenerate case is handled rather than left as a negative rect.

## Consequences

- Tests: `swiftforge-layout/tests/box_shadow.rs` (5 — the inset layer is flagged and not
  dropped, `inset` is honoured after the color and is not read as a length, and an outer
  layer in the same list stays outer in source order), `swiftforge-display/tests/
  inset_shadow.rs` (4 — the ops of a box come out outer shadow, background, inset shadow,
  border; the op's rect is the padding box with the inner radius 20 − 5 and its blur
  carried through; a borderless box shadows its own edges; an ancestor's `overflow:
  hidden` clip rides along) and `swiftforge-page/tests/box_shadow.rs` (4 more —
  `spread: 10px` paints exactly 3600 px with a clear 80×80 middle; `10px 0` leaves
  exactly the 1000px left strip; a 20px blur is the mirrored ramp 0.475 / 0.225 / 0 at
  the edge, 5px in and 10px in, >2000 blended px; and with a 10px blue border the ring
  starts inside the border, whose pixels stay blue).
- `Paint::BoxShadow` now carries `inset`: the damage bounds of an inset op are the
  padding box (it cannot reach outside it), and `paint_shift` compares the flag, so the
  incremental renderer keeps moving shadows correctly.
- `content_bottom` no longer adds an inset shadow's offset and blur to the scrollable
  height: an inset shadow is inside its box.

## Limits

- **Inset shadows are not part of the box's own `overflow`**: they are clipped by
  ancestors only, like the background. That is right for `overflow: hidden` on the same
  box (the shadow is inside it anyway) and wrong only if a `border-radius` is bigger than
  the box allows, where CSS clips the shadow to the padding box's shape — which is what
  the padding box's coverage already does here.
- **A negative spread** on an inset layer grows the shape past the padding box, so the
  layer paints nothing; CSS would paint a hairline. Not modelled.
- The blur is still the linear ramp of decision 0029, not a gaussian.
- Inset layers are painted per layer, with no merging, and are not animated.
- A box with `opacity` below 1 blends its shadow and its background separately instead of
  compositing them as a group; with an inset shadow over a background that shows as a
  slightly different edge than the browser's.
