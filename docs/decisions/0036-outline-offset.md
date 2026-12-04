# 0036 — `outline-offset`: the ring's gap from the border box

Status: accepted (2026-12-04).

## Context

0035 paints an outline as a border ring on a rect inflated by the outline's width, so the ring
sits flush against the border box. CSS's `outline-offset` puts a gap there (and, negative, pulls
the ring inside the box), which is what focus rings on inset controls use — `outline: 2px solid;
outline-offset: -2px` draws a ring just inside the element instead of just outside it.

`outline-offset` is a property of its own: the `outline` shorthand does not set it, and it accepts
a negative length.

## Decision

**The ring is laid on a rect inflated by `outline-offset + outline-width`.** The band is still
`outline-width` wide, painted inwards from that rect's edge, so the band's inner edge lands exactly
`outline-offset` px outside the border box: the offset is the gap. Nothing else changes — same
`Paint::BorderRect`, same color, style and square corners as 0035.

- **Negative offsets** put that inner edge inside the border box, so the ring paints over the
  box's own border (and content) rather than outside it. That is what a browser does.
- **Clamped per axis**: a negative offset halves the available room on each axis
  (`max(-width/2)`, likewise for the height), so a huge negative offset leaves a zero-width rect
  instead of an inverted one. Below that there is nothing to paint, and the rect never goes
  negative.
- **A lone offset paints nothing**: the resolution returns "no outline" (width 0) whenever the
  style is `none` or the width is 0, offset or not.
- The offset is resolved as a length through `Value::to_px`, so `px`, `em`, `rem`, `calc()` and a
  bare number are accepted, and `-4px` parses. It is **not** cleared from the synthetic table-row
  box's paint fields for a different reason than the rest: with `outline_width` reset to 0 the
  offset cannot paint.

## Consequences

- A `100 × 50` box at `(20, 20)` with `outline: 4px solid` and `outline-offset: 6px` lays its band
  on a `120 × 70` rect at `(10, 10)`: `120·70 − 112·62 = 1456` painted pixels, with the 6px gap
  between the box (edge at `x = 20`) and the ring (outer edge at `x = 10`) left white.
- The same box with `outline-offset: -4px` cancels the band's own thickness: the ring is the
  border box, banded 4px inwards, `100·50 − 92·42 = 1136` pixels, none of them outside the box.
  A sibling still starts at the border box's bottom, whatever the offset.
- Tests: `swiftforge-display/tests/outline.rs` (2 — the ring is laid on the border box inflated by
  `offset + width` with the outline's own band width, the box unmoved and the offset resolved onto
  the box; a `-4px` offset lays the band on the border box itself, and an offset with no outline
  emits no ring) and `swiftforge-page/tests/outline.rs` (2 — exactly 1456 green pixels with the
  white gap read at chosen coordinates and the ring's four bands found where the offset puts them;
  `-4px` gives exactly 1136 pixels inside the box, nothing above it, and the bottom band's last
  row).

## Limits

- **Percentages are accepted** as a fraction of the containing block's width, because the length
  goes through `Value::to_px` like every other length. CSS's `outline-offset` is a bare `<length>`
  and rejects `%`; the difference only shows for a percentage nobody writes.
- **Below `-min(width, height) / 2`** the ring's rect collapses to zero width or height, so nothing
  paints. A browser would keep drawing a band at the edge of what is left of the box.
- An offset does not change `DisplayList::content_bottom`: the op's rect already includes it, as in
  0035.
- `outline-offset` grows the ring's `border-radius` with its rect (0037), so the gap stays
  uniform along a curved edge.
