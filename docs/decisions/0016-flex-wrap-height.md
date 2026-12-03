# 0016 — A wrapping flex container is as tall as its lines

Status: accepted (2026-12-03).

## Context

`flex-wrap: wrap` looked unimplemented — the positioning pass even discarded the
flag with a `let _ =`. Writing the tests first showed otherwise: items *did* wrap
onto further lines, and `position_flex` already grew the container to hold them.
What was wrong was the height, in two ways:

1. **A trailing gap.** `y_offset` accumulated `line_height + gap` per line, so the
   final height counted a gap after the last line: two 40px lines with `gap: 10px`
   made a 100px container instead of 90px, and it happened to be right only with
   no gap.
2. **The height was only known after positioning.** `build_flex` sized the
   container as its tallest item (40px), and the correct height was patched in
   during positioning. Anything that reads a box's height *before* positioning
   never saw it — a table cell, whose row height is taken when the cell is built,
   stayed one line tall around a two-line flex box.

## Decision

**The build knows the lines.** When the container wraps and has a definite width,
`build_flex` lays the items out into lines itself (the same overflow rule the
positioning pass uses: a line breaks when the next item plus a gap would exceed the
width) and sets the cross size to the sum of the line heights plus the gaps
between them. A single line keeps the old behaviour exactly.

**The positioning pass only grows the container.** It still places the lines and
then takes `max(current height, last line's bottom)`, with the trailing gap
removed. Taking the max means an explicit `height` that is *larger* still wins.

**`align-content` shares the spare height between the lines.** A wrapping
container taller than its lines (an explicit `height`, or a box stretched by its
parent) distributes the free cross-axis space according to `align-content`:
`flex-start` packs at the top, `center` splits it above and below, `flex-end`
packs at the bottom, `space-between` puts it all between the lines,
`space-around` gives each line an equal share split at its edges, and
`space-evenly` makes every gap (edges included) the same. The default `stretch`
has nothing to stretch (the container was sized to its lines), so it packs like
`flex-start`.

## Consequences

- Tests: `swiftforge-layout/tests/flex_wrap.rs` (5 — items wrap onto further lines
  and the fourth starts a new line at the left; the container is as tall as its
  lines and the last line fits inside it; a gap counts once between lines; without
  `flex-wrap` nothing breaks; a wrapped flex inside a table cell makes the row two
  lines tall), `swiftforge-layout/tests/align_content.rs` (7 — flex-start, center,
  flex-end, space-between, space-around and space-evenly place the two lines of a
  200px container at 0/40, 60/100, 120/160, 0/160, 30/130 and 40/120; and a
  container as tall as its lines ignores it) and `swiftforge-page/tests/flex_wrap.rs`
  plus `swiftforge-page/tests/align_content.rs` (3 — the container's background
  covers both 40px lines, the block after it starts below, and `center` paints the
  lines 60px from each edge while `flex-start` packs them at the top).

## Limits

- **Row direction only.** `flex-wrap` on a `column` container is ignored: columns
  never wrap, so a column flex box taller than its container overflows.
- **`wrap-reverse`** is parsed as "wrap" and stacks lines downwards, not upwards.
- **`align-content: stretch` does not stretch lines.** It packs them from the top;
  only a line stretched by its own content (`align-items`) grows.
- `align-content` applies to row containers only, since column containers never
  wrap.
- An explicit `height` smaller than the lines is overridden by them (the box grows
  to fit) instead of letting them overflow.
- Lines are broken on the items' content sizes at build time; an item that grows
  (`flex-grow`) or shrinks afterwards is not re-wrapped, so a line can end up
  shorter than the container.
