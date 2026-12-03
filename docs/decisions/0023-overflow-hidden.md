# 0023 — `overflow: hidden` clips paint to the padding box

Status: accepted (2026-12-03).

## Context

Nothing was ever clipped. A card with `overflow: hidden`, a rounded avatar holder, a
carousel viewport or a banner whose image is deliberately larger than its box all
painted their overflowing content — usually on top of whatever follows. Steps 0021
and 0022 (border-box, `aspect-ratio`) made this more visible, since they let a box
and its content disagree in size on purpose.

## Decision

**Layout records the declaration and nothing else.** `overflow: hidden` (and `clip`)
sets a flag on the box; the flag does not change any rect, does not shrink the box to
its content, and does not re-flow anything. In CSS overflow clips, it does not
constrain, so a 200px child in a 50px box keeps its 200px rect.

**The clip travels with the paint.** The display list walks with a clip rect,
intersecting it with each hidden box's padding box, and every `DisplayItem` records
the clip that applies to it. The box's own background, border and gradient are
emitted with the *inherited* clip — overflow clips the content, not the box — while
its descendants get the new one.

**The rasterizer honors the clip.** The software canvas carries the clip for the op
being drawn and every fill/border/gradient/image loop is bounded by both the canvas
and it, so no partial drawing code has to know about clipping.

## Consequences

- Tests: `swiftforge-layout/tests/overflow_hidden.rs` (5 — `hidden` and `clip` set the
  flag, `visible` and the default do not, a 300 x 200 child in a 100 x 50 box keeps
  its rect and the box keeps its height, and the padding box is the content box plus
  the padding), `swiftforge-display/tests/overflow_clip.rs` (5 — a child is clipped to
  the padding box, a visible box clips nothing, a box is not clipped by its own
  overflow, nested clips intersect, and a text run inside a hidden box carries the
  clip) and `swiftforge-page/tests/overflow_hidden.rs` (4 — 100 x 50 painted for a
  200 x 200 child, the whole child painted without the declaration, 110 x 50 when the
  box has padding, and a child pushed 20px down painted for its remaining 30 rows).
- The `position: sticky` path shares the walk, so a sticky box inside a hidden one is
  clipped like any other content.

## Limits

- **Only clipping, no scrolling.** The box does not become a scroll container:
  there are no scrollbars, and `scrollTop`/`scrollTo` do not move a hidden box's
  content. `overflow: auto` and `overflow: scroll` are not recognized either, so they
  paint as `visible`.
- **`overflow-x`/`overflow-y` are not parsed**; clipping is always both axes.
- **The rounded clip is not applied:** a `border-radius` box still clips to its
  square padding box, so a rounded avatar crops square.
- **The CoreText path in the shell does not clip:** `collect_text_runs` projects the
  text runs without their clip (the software canvas, which does clip, is what the
  pixel tests measure). Text inside a hidden box is therefore cropped only through
  the software renderer until the shell carries the clip too.
- The scrollable height (`content_bottom`) still counts clipped paint, so a hidden
  box can make the page scroll further than CSS would.
