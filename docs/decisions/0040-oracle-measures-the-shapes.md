# 0040 — An independent oracle measures the shapes

Status: accepted (2026-12-04).

## Context

Every shape decided so far was proven against figures worked out by hand: 0027–0039 each pin
coordinates, arc lengths and pixel counts in their tests. The figures come from the same formula
the code uses, and this session showed what that costs — a dash boundary read as `38.5` where it
opens at `37.5`, a corner centre put at `40` instead of `30`, and a 20×20 ring called too short for
two dashes when it had four sample points inside them. Each time the test was wrong, not the
engine, and each time the mistake was only caught because another number happened to disagree.

A second painter that shares no code with the rasterizer answers a different question. Not "does
the code do what I wrote down", but "does it draw the shape" — and it answers for every pixel,
not for the ones someone thought to look at.

## Decision

**`swiftforge-oracle` is a workspace crate that draws the same display lists with `tiny-skia` and
diffs the two pictures.**

- **One input, two painters.** The shapes are built as `swiftforge_display` paint ops — the
  engine's own types — and handed to `swiftforge_render::render_without_text` and to `tiny-skia`
  on the same opaque white canvas. The reference mirrors a display list; it never describes a
  shape a second time. Text is skipped because the software backend draws block stand-ins.
- **The measure is masked to what was painted.** A pixel nobody painted is not a sample: a 20×20
  shape on a 400×400 canvas would otherwise dilute every mean by 400. `covered` counts the union
  of the two silhouettes, `mean` is the mean of each painted pixel's largest channel error, `max`
  and `worst` name the worst pixel and where it is.
- **A budget is a tolerance plus a share.** `Budget::new(tolerance, over_fraction)`: a painted
  pixel is *over* when its error is above `tolerance`, and the diff passes when
  `over ≤ over_fraction · covered`. The corpus uses `16` levels and `0.5 %`, declared once as
  `Budget::CORPUS` and handed to the diff, so a diff is only ever judged at the tolerance it was
  counted at. Sixteen is one step of the engine's 1/16 supersample over the ink's 223 levels
  (`13.9`) plus its rounding.
- **The reference refuses what it cannot reproduce**, with a message saying why: a ring whose
  sides differ in width (the engine joins corners by nearest edge), in color, or in style (a dash
  is a length along the path, not a stroke), a blurred shadow (a linear stand-in for a gaussian),
  an inset shadow, an image, a gradient. Each refusal is a boundary, not a tolerance: a comparison
  of two different shapes would blame the engine for the reference's approximation.
- **Arcs are chords, not cubics.** `tiny-skia` flattens a cubic with a tolerance coarse enough to
  cut inside the curve: its own `push_circle` comes out `7.4 px²` short of `πr²` at `r = 20` and
  `6.3 px²` short at `r = 10`, non-monotonically. The same circles as a polyline of 128 chords land
  within `0.3 px²`, which is its antialiasing's own noise. `chords_per_quarter` keeps a chord
  `0.005 px` from the circle: 36 chords for `r = 20`, 79 for `r = 100`.
- **The corpus uses whole-pixel geometry**, because the engine measures a straight edge at the
  pixel centre and the reference covers it exactly. A square at `x = 10.3` paints twenty whole
  columns here and nineteen whole plus two fractional ones there: the area is right, the place is
  off by up to 56 levels on two columns. That divergence is pinned by a test rather than hidden in
  a tolerance.

## Consequences

The instrument is five steps, each with a geometry test and a pixel test:

- `tests/instrument.rs` — the measure itself: a square agrees exactly, only painted pixels count,
  a one-pixel shift is rejected and named, the mean is over painted pixels, and the fractional-edge
  limit above. *No tolerance can hide a broken measure.*
- `tests/rounded_fill.rs` — the arc: both painters hold `wh − (4 − π)r²` to `2 px²`, the radius is
  clamped to half a side (and a claimed 50 px radius paints the 30 px picture), a clamped radius is
  a disc, and the chord count keeps the arc within `0.005 px`.
- `tests/ring.rs` — the ring: the area is the difference of two rounded rects, a border wider than
  its radius has square inner corners, a ring that swallows its box is the box, and the five
  refusals above.
- `tests/clip_and_shadow.rs` — the compositions: a clipped fill covers the clip's area once, a clip
  larger than the shape changes nothing, a hard shadow is the silhouette grown by its spread, a
  square box's shadow stays square, and an inset shadow is refused.
- `tests/opacity_and_overlap.rs` — the blends: a fill at half opacity inks half its area (and a
  rounded one at 0.35), a ring and a hard shadow at half opacity ink half their ring and their
  silhouette — so the border path and the shadow path are exercised with an alpha below one, not
  only the fill — a ring whose sides carry `0.5` **and** whose box opacity is `0.5` inks a quarter,
  the same picture as a single `0.25` to the pixel (the one op the display list gives two alphas),
  a ring and a shadow at half opacity under a clip cut at their symmetry axis ink a quarter of
  their area — half by the clip, half by the alpha — where the reference stops filling the canvas
  and composites a layer through a mask, and the covered mask is exactly half of the unclipped one
  (`1106` of `2212`, `1284` of `2568`), a **rounded** clip puts that mask's corner bands in play — a
  square ring under a clip of its own box at radius 8 keeps the clip's rounded rect minus its hollow
  (`2249` of `2304 px²`) and a square shadow under a 14px clip inks the clip's rounded area, both
  halved by the opacity, a **rounded fill under a rounded clip that cuts its corner** inks the
  clip's rounded rect once — a wider radius on the same box sits strictly inside the fill — while
  `32` painted pixels carry the fill's arc and the clip's arc at once, the one place the engine's
  product of two 4×4 coverages meets the reference's layer painted at one coverage and masked by
  the other, two fills at
  `0.5`, each under its own rounded clip, stack to `0.5 · outer + 0.25 · inner` (one ink, so the two
  blends compose linearly and the area stays exact; a clip shared by both ops would be `1800 px²`
  short), two overlapping fills paint `2800 px²` (the union, never the sum), and the
  overlap holds half of the second ink over the first, so swapping the two ops moves it by tens of
  levels and the corpus can see the order.

Measured, at tolerance 16 and a 0.5 % budget:

| shape | painted px | max | mean | over 16 |
| --- | --- | --- | --- | --- |
| 60×60 fill, r20 | 3308 | 1 | 0.01 | 0 |
| 30×30 fill, r4 | 896 | 1 | 0.00 | 0 |
| 40×40 disc, r20 | 1308 | 1 | 0.02 | 0 |
| 100×100 fill, r30 | 9312 | 15 | 0.01 | 0 |
| ring 100×60, r16, w8 | 2212 | 14 | 0.05 | 0 |
| ring 80×80, r10, w14 | 3628 | 1 | 0.00 | 0 |
| ring 40×40, r6, w2 | 309 | 14 | 0.10 | 0 |
| ring 60×60, r8, w30 | 3568 | 15 | 0.02 | 0 |
| clip 80×80 r24 over a 120 fill | 5972 | 14 | 0.01 | 0 |
| hard shadow 52×52, r14 | 2568 | 14 | 0.03 | 0 |
| 40×40 fill at opacity 0.5 | 1600 | 0 | 0.00 | 0 |
| 60×60 fill, r20, at opacity 0.35 | 3308 | 2 | 1.00 | 0 |
| two 40×40 fills, CLAY at 0.5 overlapping INK | 2800 | 0 | 0.00 | 0 |
| ring 100×60, r16, w8, at 0.5 | 2212 | 7 | 0.02 | 0 |
| hard shadow 52×52, r14, at 0.5 | 2568 | 7 | 0.01 | 0 |
| ring 100×60, r16, w8, colour alpha 0.5 × opacity 0.5 | 2212 | 4 | 0.04 | 0 |
| hard shadow 52×52, r14, at 0.25 | 2568 | 4 | 0.02 | 0 |
| ring 100×60, r16, w8, half clip, at 0.5 | 1106 | 7 | 0.01 | 0 |
| hard shadow 52×52, r14, half clip, at 0.5 | 1284 | 7 | 0.01 | 0 |
| square ring 100×60, w8, 8px rounded clip, at 0.5 | 2272 | 7 | 0.02 | 0 |
| square shadow 52×52, 14px rounded clip, at 0.5 | 2568 | 7 | 0.01 | 0 |
| two fills at 0.5, one rounded clip each | 9708 | 0 | 0.00 | 0 |
| 100×100 fill, r20, under a 22px clip on its own box, at 0.5 | 9640 | 7 | 0.00 | 0 |

Both painters also hold the analytic area of every shape to `2 px²`: the engine reads high by at
most `1.3 px²` (0.02 % of a 6000 px² shape) and the reference within `0.5 px²`. A radius or an
inner rect that is not the one asked for moves an area by tens of px², so the geometry tests fail
long before the pixel budgets would.

The engine itself is untouched: the crate adds a workspace member, no dependency (`tiny-skia` 0.11
was already there for SVG), and nothing in the library the shell links.

## Limits

- **A shadow has one alpha, not two.** The `BoxShadow` op has no colour alpha: the builder folds
  `shadow.color.3` into the opacity (`opacity: box_opacity * shadow.color.3`), so `rgba(…, 0.5)` on
  an `opacity: 0.5` box reaches both painters as `0.25` and the corpus can compare that quarter —
  not the multiplication. The multiplication is pinned where it happens, by
  `swiftforge-display/tests/shadow_opacity.rs`, which reads the op the builder emits for four
  combinations of the two factors.
- **What it cannot compare keeps its own tests.** Dashes and dots (`border_stroke.rs`,
  `dashed_border.rs`), rings whose sides differ (`border_stroke.rs`), blurred and inset shadows
  (`box_shadow` tests), text, gradients and images: the reference refuses them, so they are still
  proven by the figures 0031–0039 pin.
- **The oracle proves the shape is *this* shape, not that a browser would draw it.** A decision
  that differs from browsers on purpose — 0028's single radius, 0032's corner precedence, 0038's
  outer-boundary phase — passes here by construction.
- **A partial opacity is a level off by construction.** The engine blends with the `f32` opacity,
  the reference with the 8-bit alpha it rounds it to: a translucent shape therefore sits a level
  from the reference everywhere, not only on its edge (mean `1.00`, max `2` on the 0.35 fill), and
  up to `7` where an antialiased edge meets it, because there a 4×4 supersample and a `2/255` alpha
  difference both land on a half-covered pixel (the ring and the shadow at 0.5). The budget absorbs
  it. An opacity applied twice, or dropped, is not a level of difference but
  half an area, and the geometry test reads that.
- **One 1/16 coverage step is invisible to it.** A corner may be `14` levels from the analytic
  circle and the budget absorbs it; an error smaller than a quarter-pixel's coverage cannot be
  told from quantization. Making the engine's coverage exact is a separate decision (0027/0028),
  and the fractional-edge test says when that day has come.
- **The corpus is thirteen shapes on whole pixels**, not a page. It measures the painter, not the
  layout that feeds it.
