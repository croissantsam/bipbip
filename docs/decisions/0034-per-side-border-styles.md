# 0034 — One border line style per side

Status: accepted (2026-12-04). Completes 0031 and 0033.

## Context

The ring carried **one** line style. `resolve_border` collected a single `style_code` and
deliberately degraded it: as soon as two painting sides disagreed, it wrote `0` — a solid
ring. The test `sides_that_disagree_fall_back_to_a_solid_ring` pinned that, and 0031's
limits listed it. So `border: 10px dashed; border-left-style: solid` drew four dashed
sides, and a single `border-top-style: dotted` was invisible.

The mask itself was already per pixel and already knew which side owned a pixel
(`border_side_at`, 0033), but it took one style for the whole ring, so the owner test could
not change the cut.

## Decision

**The style belongs to the side, like the width and the color.**

```rust
// layout
pub border_styles: [u8; 4],        // top, right, bottom, left: 0 solid, 1 dashed, 2 dotted
// display
Paint::BorderRect { styles: [u8; 4], … }
```

`resolve_border` records each painting side's code in its own slot and no longer merges
them, so the degradation is gone. Sides are read through the unchanged precedence chain
(`border-{side}-style > border-{side} > border-style > border`), which means a 4-value
`border-style: solid dashed dotted solid` maps top, right, bottom, left.

**A pixel is masked with its owner's style and its owner's width.** `border_stroke_on` takes
the four styles, picks the side, and hands it with `styles[side]` to `side_stroke_on`, which
does the dash fitting with `side_width(widths, side)` — the dash of a 20px side is twice as
long as the dash of a 10px one, and the top and bottom cut along x while the left and right
cut along y. A solid style paints whole, so every 0031 assertion holds. That entry point has
since grown into three: 0038 measures the phase along the path, 0039 joins the four sides
into one motif when they agree, and the style guard now sits once for both (`ring_stroke_on`).
The per-side fit described here is what a ring whose sides disagree keeps.

`draw_border` resolves the side **once** per pixel and uses the answer for both the color
and the dash phase, which is also what the 0033 review flagged: the color pick and the mask
used to look the side up twice for a dashed ring.

## Consequences

- A mixed ring is painted side by side. On a `100 × 100` box with a 10px border (border box
  `120 × 120` at `(100, 100)`, ring 4400 px, top and bottom owning `1110` and left and right
  `1090` once the four `10 × 10` corners are shared 55/45):
  - **dashed top among solid sides**: the top cuts 30px dashes along x — the gaps share what
    is left, so `x 100..129` and `x 190..219` — and paints `510` of its `1110` pixels; the
    three solid sides paint `3290`, so the ring shows `3800` red pixels and a 60px white gap
    in the top band.
  - **dotted right among solid sides**: dots of 10 rows with 12-row gaps, six of them, so
    `490` of its `1090`; with the other three sides solid (`1110 + 1110 + 1090 = 3310`) the
    ring shows `3310 + 490 = 3800`.
  - **dashed top and dotted left**: each keeps its own cut, `4400 − 600 − 600 = 3200`.
- Tests: `swiftforge-display/tests/border_side_styles.rs` (3 — the four-value shorthand maps
  one style per side; a mixed ring keeps `[1, 0, 0, 2]` for top, right, bottom and left and
  leaves the widths alone; a widthless side contributes no style and a `none` side stays out
  of the ring) and `swiftforge-page/tests/border_side_styles.rs` (3 — the numbers above, read
  as per-pixel dash/gap runs along the relevant band and as a total). The display test
  `sides_that_disagree_fall_back_to_a_solid_ring` became
  `sides_that_disagree_each_keep_their_own_style`.
- Only the sides that have a width can be cut: a `border-style: none` side, or one with a
  zero width, is not in the ring at all (0032), so it contributes nothing to `styles`.

## Limits

- **The dash phase is per side, not continuous around the ring.** The top starts its pattern
  at its left corner, the right at its top corner, and so on, so two adjacent cut sides can
  meet on a dash against a gap. CSS does not require continuity either, but a browser's phase
  is not reproduced pixel for pixel.
- `double`, `groove`, `ridge`, `inset` and `outset` are still painted as solid lines
  (`styles` holds `0` for them): only dashed and dotted are cut.
- `border-radius` still does not curve the dashes: a cut side's dashes are straight bands of
  its own axis, even where the ring turns the corner.
- The join between two cut sides is the per-pixel nearest-edge split of 0033, unchanged by
  the style: a corner pixel whose owner is in a gap is not repainted by the other side.
