# 0025 — A rounded `overflow: hidden` clip

Status: accepted (2026-12-03).

## Context

Decision 0023 clipped `overflow: hidden` content to a **square** padding box, and 0024
handed that clip to the shell. Every rounded avatar, card thumbnail and pill button
with `border-radius` + `overflow: hidden` therefore cropped its picture square while
being drawn with rounded corners itself — a mismatch visible on the first page that
uses the pattern.

## Decision

**The clip carries its radius.** `swiftforge_display::Clip` is now a rect plus a
`radius`, and the display walk fills it from the hidden box's own `border-radius`
(the same value the box's background already paints with). Intersecting clips keeps
the **innermost** radius: a rounded box inside a square one stays round, and an
unrounded box inside a rounded one inherits the corners it is already inside.

**The rasterizer honours the corners.** The canvas keeps the clip for the op being
drawn and tests each pixel against `inside_rounded` (the same helper the rounded
background fill uses) in every fill loop — background, gradient, border, image, and
therefore the glyph blocks of the software text renderer. The per-pixel test only
runs when the clip has a radius, so square clips pay nothing.

**The shell honours them too.** The text-run JSON's clip grew a fifth number
(`[x, y, w, h, r]`), and `PageSurfaceView` clips CoreText with `CGPath(roundedRect:)`
when the radius is non-zero, keeping the plain rect path otherwise.

## Consequences

- Tests: `swiftforge-display/tests/overflow_clip.rs` (3 more — a hidden box's
  `border-radius` becomes the clip's radius while its own paint stays unclipped, an
  inner rounded clip keeps its 8px radius inside a square ancestor, and scrolling
  moves the clip with the paint it belongs to) and
  `swiftforge-page/tests/rounded_clip.rs` (4 — a 100px box with a 50px radius paints
  ~7854 red pixels with cropped corners and a painted middle, the same box without a
  radius paints all 10000, a 10px radius crops ~86 pixels at the four corners only,
  and a rounded box inside a square hidden ancestor leaks nothing).
- The radius is **not** rescaled when clips intersect: a radius larger than the
  intersected box is clamped by `inside_rounded`'s own `min(width, height) / 2` rule,
  so it degrades to a pill rather than overshooting.

## Limits

- **No anti-aliasing:** corner pixels are in or out, so a large radius shows a visibly
  stepped edge.
- **One radius for all four corners**, since `border-radius` is stored as a single
  value by layout; per-corner radii are not modelled.
- The **border box vs padding box** distinction is not applied: the clip follows the
  padding box with the box's radius, where CSS insets the rounded clip by the border
  width.
- Text is rounded in the shell but the **CoreText path itself is not observed**: the
  Swift change is covered by the app building plus the Rust JSON tests.
