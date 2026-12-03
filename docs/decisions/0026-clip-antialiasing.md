# 0026 — The rounded clip edge is antialiased

Status: accepted (2026-12-03).

## Context

Decision 0025 gave the `overflow: hidden` clip a radius, but the corner test was
binary: a pixel's centre was either inside the rounded rect or not. A 50px radius on a
100px box therefore painted a visibly stepped circle — the very shape the feature
exists to render — and every rounded avatar carried a jagged edge.

## Decision

**Coverage instead of membership.** `Canvas::clip_coverage(x, y)` answers how much of
a pixel is inside the clip, 0..1:

- no clip, a square clip, or a pixel outside the corner bands → `1.0` without any
  sampling, so square clips cost nothing;
- inside a corner band → the pixel is supersampled on a 4x4 grid (16 samples through
  the same `inside_rounded` helper the rounded background uses) and the fraction
  inside is the coverage.

**Every fill composites with that coverage**: `fill_rect`, `fill_rect_rounded`,
`fill_gradient`, `draw_border` and `draw_image` fold it into their alpha (a new
`Canvas::blend` does the composite), and the software text renderer inherits it because
its glyph blocks go through `fill_rect`. Images were previously *copied* into the
canvas; they are now composited, so a half-covered edge pixel keeps the background
showing through instead of being replaced by raw source bytes.

## Consequences

- Tests: `swiftforge-page/tests/clip_antialiasing.rs` (4 — a 100px box with a 50px
  radius paints 7854 ± 1% pixels of red, the analytic circle, with more than 150
  blended edge pixels; an oversized `border-radius: 200px` clamps to the same circle;
  the arc leaves more than 30 half-covered pixels and the painted mass is within a
  quarter of the perimeter of the analytic area, which a hard clip cannot reach; and a
  square clip still has exactly 10000 solid pixels and zero blends).
- The existing `rounded_clip.rs` tests still pass unchanged: the "cropped corner"
  counts stay correct because coverage conserves area.
- The measurement trick that makes these tests exact: red over white leaves `r` at
  255 and lowers `g` by exactly the coverage, so `(255 − g) / 255` *is* the coverage —
  no colour guessing.

## Limits

- **The box's own rounded background is still hard-edged**: `fill_rect_rounded` tests
  its own radius per pixel centre. Only the clip's edge is antialiased here.
- **4x4 supersampling** gives 17 coverage levels; a very large radius is smooth at
  screen scale but not gradient-free under magnification.
- **No gamma-correct blending**: coverage is composited in sRGB space, so the edge is
  slightly dark compared with a linear-light composite.
- **The shell is not covered**: CoreText's clip uses `CGPath(roundedRect:)`, whose
  antialiasing is CoreGraphics' own; this decision and its tests are about the
  software canvas.
