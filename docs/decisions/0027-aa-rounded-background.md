# 0027 — A `border-radius` background is antialiased everywhere

Status: accepted (2026-12-03).

## Context

Decision 0026 antialiased the **clip**, but a box's own rounded background still tested
pixel centres (`inside_rounded` per pixel), so an avatar or a card with `border-radius`
and no `overflow: hidden` kept a stepped edge. Worse: while measuring it, the page
canvas turned out to ignore `border-radius` entirely — `render_without_text` painted
every `FillRect` with the square `fill_rect`, so the image the shell displays had
**no rounded corners at all**.

## Decision

**One coverage helper for both.** `rounded_coverage(rect, radius, x, y)` returns how
much of a pixel is inside a rounded rect: pixels outside the corner bands are wholly in
or out (no sampling), corner pixels are supersampled 4x4 through the same
`inside_rounded` geometry as before.

- `Canvas::clip_coverage` is now a thin wrapper over it.
- `fill_rect_rounded` — the box's own background — multiplies that coverage by the
  clip's and blends once, so a rounded background is smooth with or without
  `overflow: hidden`, and a box inside a rounded clip is not clipped twice.

**The square path was the real bug.** `render_without_text` now calls
`fill_rect_rounded` (which falls back to `fill_rect` at radius 0), so the shell's page
image finally shows the radii the layout and the clip already knew about.

**Gradients stopped quantizing the clip edge.** The gradient loop samples its colour per
2x2 or 4x4 cell for speed and had applied the clip's coverage per cell, stepping a
rounded edge by the cell size; the coverage is now applied per written pixel (only when
the clip is rounded).

## Consequences

- Tests: `swiftforge-page/tests/rounded_background.rs` (4 — a 100px box with a 50px
  radius and no `overflow` paints 7854 ± 1% pixels, the analytic circle, with more than
  150 blended edge pixels and more than 30 half-covered ones; a 200 x 120 box with 60px
  corners paints 20910 ± 1%, its edges solid at the middle and its corner mostly
  cropped; a square background is still exactly 10000 solid pixels; and the same box
  with `overflow: hidden` is not clipped twice).
- The existing clip tests are unchanged: coverage conserves area, so the corner counts
  they assert still hold.

## Limits

- **The border ring is still hard-edged**: `draw_border` tests its own radius per pixel
  centre, so a thick rounded border keeps a stepped inner and outer edge.
- **No gamma-correct blending**, as in 0026: coverage is composited in sRGB space.
- **4x4 supersampling** gives 17 coverage levels; a radius above ~100px at 1x is smooth
  but not gradient-free under magnification.
- **The shell's text path** keeps CoreGraphics' own antialiasing; only the software
  canvas is covered here.
