# 0032 — A border side that does not paint owns no pixel

Status: accepted (2026-12-04). Fixes 0031.

## Context

`border-left: 10px dashed` left the top of its strip unpainted: the first rows of the
border ring stayed white, and the dashes started a few rows lower than they should.

Two separate causes, both in the code 0031 added:

1. **`border_stroke_on` let a side with no width win the nearest-edge test.** The side a
   pixel belongs to was the one whose outer edge the pixel was nearest, all four sides
   considered. On a left-only border the ring is the left strip, but a pixel in its top
   rows (or its bottom rows) is nearer the *top* (or *bottom*) edge, whose width is 0 — and
   a zero-width side painted nothing, so those pixels were dropped. The lost region is the
   triangle where `py − top < px − left`, which for a 10px strip is 45 of its 600 painted
   pixels, and it is exactly the "first lines" that were missing.
2. **The per-side shorthand was not parsed at all.** `resolve_border` read `border`,
   `border-{side}-style`, `border-{side}-width` and `border-{side}-color`, but never
   `border-left: 2px dashed`, so the reported snippet painted *no* border, not a partial
   one. Fixing only the mask would have left the reported case invisible.

## Decision

**Only sides that paint take part in the owner test.** The four candidates are filtered by
`width > 0` before the nearest-edge comparison, so a zero-width side can never claim a
pixel; when no side has a width the mask returns false. Everything else about the pattern
is unchanged: each side keeps its own dash length, its own axis (x for the top and bottom,
y for the left and right) and its own start corner.

**The per-side shorthand is read**, and it outranks the box-wide longhands:
`border-{side}` supplies the style, the width and the color of that side, and a side that
names no style still does not paint. So `border-left: 2px dashed #f00`,
`border-left: 2px dashed` (color from `currentColor`) and a mix of a `border` shorthand
with one side's shorthand all resolve.

**Only a side that paints decides the ring's line style.** The style code is accumulated
after the `width > 0` check, so the widthless sides a box-wide `border-style` also styles
cannot drag a single painted side back to `solid`.

## Precedence

The cascade here keeps *one computed value per property name*, so the source order between
a side's shorthand and the box-wide longhands is gone — and CSS resolves that order by
source position, which this engine has already discarded by the time borders are read. A
fixed rule replaces it: **the narrower form wins.**

```
border-left-style  >  border-left  >  border-style  >  border
border-left-width  >  border-left  >  border-width  >  border
border-left-color  >  border-left  >  border-color  >  border
                                       … >  currentColor
```

So `border-left: solid` beats a box-wide `border-style: dashed`, exactly as
`border-left-style: solid` does — and the side's longhand still beats the side's shorthand,
because `border-left-width: 2px; border-left: 20px dashed` is a width override, not an
override of the side.

The first version of this decision put the side shorthand *after* the box-wide longhands,
so `border-style: dashed; border-left: solid` painted a dashed ring: the side's own form was
read only when nothing box-wide named a style, which is backwards from what the form means.
The tests below pin the corrected order, one assertion per rung.

## Consequences

- Tests: `swiftforge-render/tests/border_stroke.rs` (`a_side_without_a_width_never_owns_a
  _pixel`: the first row of a 2px left-only strip is painted, its 6px dash ends at 6, a
  bottom-only border is measured along the bottom's x, a right-only border starts at its own
  corner, and no-width sides paint nothing; `the_nearest_side_owns_a_corner_pixel` now also
  shows a pixel that the top side's x pattern paints where the left side's y pattern would
  be in a gap) and `swiftforge-page/tests/dashed_border.rs`
  (`a_single_sided_dashed_border_paints_its_whole_strip`: `border-left: 10px dashed` paints
  exactly 600 pixels — 10 columns of 100 rows, two 30px dashes and a 40px gap — with its
  first and last rows painted, instead of the 555 that the bug produced).
- The ring geometry is untouched: `draw_border` still computes the ring as the border rect
  minus the rect inset by the per-side widths, so a single-sided border paints a strip.
- Nothing changes for a box whose sides all have a width, which is what the existing dashed
  and dotted pixel tests pin down.
- `swiftforge-layout/tests/border_precedence.rs` pins the order itself (4 — with only the
  left side painting, `border-style: dashed` plus `border-left: dotted` is a dotted ring and
  `border-left: solid` a solid one, while `border: 10px dashed` plus `border-style: dotted`
  is dotted with the shorthand's width; the side's longhands beat its shorthand for width,
  style and color; the side shorthand's `20px` and `#0000ff` beat `border-width: 2px` and
  `border-color: #00ff00` on that side while the other sides keep the box-wide values; and a
  widthless dashed side does not force a single painted side back to solid).

## Limits

- A side with a width but `border-style: none` is not in the ring either; the mask is only
  consulted for pixels the ring covers, so this is consistent, but the owner test is by
  width alone. Two sides with a width and different styles still fall back to a solid ring
  (0031's limit).
- `border-radius` with a single-sided border still uses the ring's outer radius, so the
  strip's ends are square and not rounded into the corner.
- **The side shorthand overrides only the components it names.** A browser resets the rest
  to their initial values, so `border-left: solid` alone is a 3px border there; here it
  names no width, so with no `border-width` or `border` shorthand in play that side has
  width 0 and paints nothing. `border-left: dashed` under a `border: 10px solid` keeps the
  10px, where a browser would fall back to `medium`.
- **A shorthand with no style and no color is not read as text.** `border: 10px` reaches the
  cascade as a single `Length` value, not a raw string, so it supplies no width; in CSS it
  would also paint nothing (`border-style` would be `none`), and `border: 10px solid` — which
  is the form anyone writes — is a raw string and resolves normally.
