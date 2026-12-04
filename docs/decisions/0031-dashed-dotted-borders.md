# 0031 — `dashed` and `dotted` borders are the ring cut into lengths

Status: accepted (2026-12-04).

## Context

Every border style was painted as a solid ring: `border-style` was parsed only to decide
whether a side painted at all, so `dashed`, `dotted`, `double`, `groove` and the rest all
came out identical. Dashes and dots are the two that are not decoration but structure —
a drop zone, a divider, a selected cell.

## Decision

**Which style.** `resolve_border` keeps the per-side style code it already read: 1 for
`dashed`, 2 for `dotted`, 0 for everything else. Sides that disagree fall back to 0, so a
mixed ring is drawn whole rather than with one side out of phase; `double`, `groove`,
`ridge`, `inset` and `outset` are 0 as well and keep painting as lines. The code lands on
`LayoutBox.border_style`, travels in `Paint::BorderRect.style`, and `paint_shift` compares
it so the incremental renderer treats a restyled border as new paint.

**The mask.** `border_stroke_on(rect, widths, radius, style, px, py)` answers whether a pixel
of the ring paints. A pixel belongs to the side whose outer edge it is nearest (which also
decides the corners), and the pattern is a length **along that side** — in x for the top
and bottom, in y for the left and right — measured from its first corner. (On a rounded ring
the length is arc length along the ring's path, corners included: see 0038; when all four
sides agree the four shares join into one motif round the whole ring: see 0039.)

- **dashed**: a dash is `3 × border-width` long.
- **dotted**: a dot is `1 × border-width` long — so a 1px dotted border is the alternating
  pixel line a browser draws.
- The **gaps are fitted**, not fixed: the number of whole dashes that fit the side is
  `floor((length + dash) / (2 · dash))` and the gaps share the rest — fitted to the whole
  perimeter when the four sides agree (0039). That keeps the dash
  length exact *and* ends the pattern with a dash at the far corner. The first version used
  a fixed period, and a 120px side with 30px dashes ended in a gap, leaving the
  bottom-right corner of every dashed box empty — the pixel test found it (2200 painted
  instead of the 2000 the fitted pattern gives).
- A side shorter than one dash is painted whole, and a zero-width side never paints.

The mask multiplies the ring coverage from decision 0028, so a dashed border keeps its
antialiased arcs and its per-side widths, and it is still one pass per border op.

## Consequences

- Tests: `swiftforge-render/tests/border_stroke.rs` (12 geometry — a solid ring has no gaps;
  a uniform 120x120 ring fits eight 30px dashes round its 480px perimeter, while a ring whose
  sides disagree fits two of them into each 120px side, measured from each side's own corner;
  twenty-four 10px dots with 10.43px gaps; a 1px border alternates every pixel
  and dashes 3 on 3 off; each side uses its own width and length; the nearest side owns a
  corner pixel and a zero-width side never paints), `swiftforge-display/tests/
  border_style.rs` (4 — `dashed` → 1, `dotted` → 2, `solid` → 0; the five styles we do not
  cut stay 0; sides that disagree fall back to 0 while four dashed sides stay dashed; a
  longhand `border-top-style: dotted` among solid sides is a solid ring) and
  `swiftforge-page/tests/dashed_border.rs` (5 pixels — a solid border still fills its
  4400px ring; a 10px dashed border paints one motif round the ring, 2299px, with the first
  dash at x 100..129, the gap 130..163 and the second dash 164..193; a 10px dotted one paints
  2222px in twenty-four dots round the ring; a 1px dotted border still alternates; a single
  dashed side still cuts its whole 600px strip).
- No ABI change: borders are painted into the page image.

## Limits

- **Mixed side styles** (dashed top, solid left) paint as a solid ring: a per-side phase and
  per-side cut would need the ring to be four independent strokes.
- **`double`, `groove`, `ridge`, `inset`, `outset`** are still solid lines, not the two-line
  or beveled forms.
- **Dashes are square-ended and do not follow a `border-radius`**: the mask is a length
  along the straight side, so on a rounded box the dashes keep their straight grid while
  the ring bends. CSS cuts them along the inner curve; this does not.
- **Dots are squares of the border width**, not circles (Firefox-style). A browser rounds
  them for wide borders.
- The pattern restarts on each of the four sides, so a dash can meet a gap at a corner even
  though the pattern itself begins and ends with a dash.
- Dashed borders are not animated (`border-style` cannot transition away from `none`, and
  there is no transition engine anyway).
