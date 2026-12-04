# 0033 — One border color per side

Status: accepted (2026-12-04). Extends 0032.

## Context

A border ring painted **one** color. `resolve_border` walked the four sides and wrote a
single `border_color` that each side overwrote, so `border-color: red green blue black`
painted a black ring — the last side resolved won — and `border-left-color: #00ff00` under
a red `border` painted the whole ring green, not the left strip.

Two causes:

1. **The color was a scalar.** `LayoutBox.border_color: Option<(u8, u8, u8, f32)>` and
   `Paint::BorderRect { color: (u8, u8, u8) }` had room for one value, so the four sides"
   colors were collapsed as they were resolved.
2. **A multi-value `border-color` never reached the border code.** `parse_value` returned
   early on any value starting with `#`, and `parse_hex("ff0000 #00ff00 …")` fails, so
   `border-color: #ff0000 #00ff00` was dropped by the cascade — the declaration was not in
   the style map at all, and every side fell back to `border: … solid #000` or to
   `currentColor`. Multi-value shorthands written with named colors or `rgb()` survived
   (`Value::Ident`) and were split correctly by `pick_shorthand`, which is what hid the gap.

## Decision

**The border carries four colors**, one per side, in the CSS order top, right, bottom,
left:

```rust
// layout
pub border_colors: [Option<(u8, u8, u8, f32)>; 4],   // None: the side does not paint
// display
Paint::BorderRect { colors: [(u8, u8, u8, f32); 4], opacity: f32, … }
```

Each side's own alpha is kept and multiplied by the box's opacity at paint time; before
this the two were folded together on the last resolved side only. A side with alpha 0
paints nothing, and `border-color: red transparent` resolves that side's color to
`(0, 0, 0, 0)` instead of letting it fall through to `currentColor`.

**A pixel is colored by the side that owns it, by the same test that owns its dash phase.**
`border_side_at(rect, widths, px, py)` (extracted from `border_stroke_on`) returns the side
whose outer edge the pixel is nearest, among the sides with a width; the renderer asks it
once and uses the answer for both the color and the dash offset, so a color can never land
on a dash the side would not have painted. Ties go to the earlier candidate — top, then
bottom, then left, then right — and a corner is split along the 45° line between the two
edges.

**`parse_value` keeps a multi-color value as text.** When a value starts with a hex color
and every whitespace-separated token is itself a color (`#abc`, `rgb(…)`, `red`,
`transparent`, `currentColor`), the whole value is stored as `Value::Ident` for
`pick_shorthand` to split. A value with a broken hex stays unparseable, exactly as before,
so nothing that used to be dropped is now interpreted.

## Consequences

- Geometry of the ring is unchanged — the ring is still the border rect minus the inner
  rect, so the four bands are `10 × 120`, `1200` pixels each on a `100 × 100` box with a
  10px border, and the four `10 × 10` corner blocks are shared. With the nearest-edge rule
  the split is 55/45 per corner, so the top and bottom get `1000 + 55 + 55 = 1110` pixels
  and the right and left `1000 + 45 + 45 = 1090`; the four together are 4400, the whole
  ring.
- Tests: `swiftforge-display/tests/border_colors.rs` (4 — the four-value shorthand maps
  top/right/bottom/left; the per-side longhands are read independently of the `border`
  shorthand; a side that does not paint has a transparent color; each side's alpha is
  carried, so `rgba(255, 255, 255, 0.25)` on the bottom is `(255, 255, 255, 0.25)` while
  the top stays opaque) and `swiftforge-page/tests/border_colors.rs` (3 —
  `border-color: red green blue black` paints 1110 red, 1090 green, 1110 blue and 1090
  black with the middle of each side its own color and the corner ties as described;
  `border-left: 10px solid` paints exactly its 10 × 100 strip in green and nothing else;
  `border-bottom-color` overrides the shorthand on the bottom band only, 1110 pixels).
- `border-color: #ff0000 #00ff00` now resolves; it used to be dropped, so it changes
  rendering for pages that wrote one (they were falling back to `currentColor`, which for
  the common `#333` text was visible). `border-color` with named colors or `rgb()` was
  already read and is unchanged.

## Limits

- The corner join is per-pixel nearest-edge, not CSS's two slanted trapezoids: with equal
  widths the two agree on the 45° diagonal, but with unequal widths (say `border-width: 2px
  20px`) the join is the bisector of the edges, not of the outer corner. Both are drawn,
  neither is left unpainted.
- A side's color alpha is never composited into RGB (`over_white`) the way background
  colors are at parse time; a translucent white side keeps its own alpha end to end, which
  is what the layout test `translucent_border_keeps_alpha` pins.
- `border-color` with more than four tokens resolves the first four; `pick_shorthand`
  ignores the rest, where a browser would drop the declaration as invalid.
- The `transparent` keyword is handled per side, but a fully transparent hex
  (`#00000000`, `#ff0000000`) is not: `parse_hex` reports no color for it, so a multi-value
  `border-color: red #00000000` is dropped whole and every side falls back. Use the keyword.
- Border styles are still one style per ring (0031): four different side styles fall back
  to a solid ring, so per-side colors are the only per-side paint attribute for now.
