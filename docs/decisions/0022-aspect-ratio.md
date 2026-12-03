# 0022 — `aspect-ratio` derives the missing dimension

Status: accepted (2026-12-03).

## Context

The engine had no `aspect-ratio`, so a card, a thumbnail or a video placeholder
written as `width: 100%; aspect-ratio: 16 / 9` collapsed to the height of whatever
content it held — zero for an empty box. Since a fixed width plus a ratio is the
standard way to reserve space for media (and to avoid layout shift while it loads),
that pattern is everywhere.

## Decision

**Parse the ratio once, in `build_box`.** `16 / 9`, `16/9` and `1.5` all are
width / height; the parser hands an unknown property back as a `Raw` token, and a
bare number arrives as `Number`, so both shapes are accepted. A non-positive ratio
is ignored.

**Derive the dimension that was not authored:**

- width authored, no height → `height = width / ratio`, which becomes the box's
  content height, so the min/max height bounds of decision 0019 still apply on top
  of it (a `min-height: 80px` floor beats a derived 56.25);
- height authored, no width → `width = height × ratio`, which is also the width
  used for line breaking;
- both authored → the ratio is ignored, as in CSS.

**The ratio beats an image's or a frame's intrinsic size**, because that is what
`aspect-ratio` is for: reserve a shape regardless of what the replaced content
would have measured. Everything that is a box gets the same treatment, so a flex
item keeps its shape too.

## Consequences

- Tests: `swiftforge-layout/tests/aspect_ratio.rs` (7 — 160px wide at 16/9 is 90
  tall, 90px tall gives 160 wide, a bare `2` is 2:1, an authored height beats the
  ratio, `min-height` still beats the derived height, a flex item stays square, and
  a box without a ratio is unchanged) and `swiftforge-page/tests/aspect_ratio.rs`
  (3 — 120 columns and 120 rows for a square, 144 × 81 for 16/9, and 180 × 60 for a
  3:1 box driven by its height).

## Limits

- **`auto` is not modelled:** `aspect-ratio: auto 16 / 9` (use the ratio only if
  the replaced content has none) parses as no ratio at all, so the `auto` keyword's
  meaning — let the image's own ratio win — is unavailable.
- **No `object-fit`:** an image with a ratio different from its intrinsic one is
  still painted at its container, but nothing crops or letterboxes it, so the
  pixels are stretched.
- **A replaced element with a ratio but no authored width fills its container**
  instead of keeping its intrinsic width (`<img style="aspect-ratio: 1">` stretches),
  where CSS would derive the height from the image's own width.
- The ratio applies to the **content box**, so with `box-sizing: border-box` the
  border box keeps the authored size and the padding comes out of it — verified by
  `border_box_keeps_the_border_box_at_the_ratio` (200px square, 10px padding: 180px
  of content, 200 x 200 painted).
- A percentage height (`height: 50%`) still resolves against 0, so a ratio cannot be
  driven by a percentage height inside an auto-height parent.
- Anything inside a ratio-sized box is **not re-laid-out** to the new height: it
  occupies the derived content box and overflows if taller, like the min/max limits.
