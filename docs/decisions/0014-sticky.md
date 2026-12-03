# 0014 — `position: sticky` sticks at paint time

Status: accepted (2026-12-03).

## Context

`position: sticky` was parsed and then treated as `relative`: the box was moved by
its `top`/`left` inset once, at layout, and never again. A sticky header therefore
sat 0 or 20 px lower than where it belonged — a permanent visual bug on every
site that uses one (documentation sidebars, table headers, app toolbars) — and it
did not stick to anything.

The engine has no scrolling layout. Scrolling is a translation of the display
list: `InteractivePage::redraw` shifts the cached list by the scroll delta and
re-rasterizes (~1.5 ms), instead of re-running the cascade and layout (~35 ms).
Re-laying out on every wheel event to compute sticky positions would throw that
away.

## Decision

**Layout leaves sticky boxes alone.** A sticky box is laid out exactly where the
flow puts it, takes its space, and moves nothing around it. Only the relative
branch of `position_children` applies an inset now.

**The display list knows which items stick.** While walking the tree,
`build_display_list` recognises a sticky box (`position == 4`, a `top` inset, a
non-zero height) and defers its whole paint-op run:

- the box's items are emitted **after** the rest of the page, because a
  positioned box paints above content merely in flow — this is what lets a sticky
  header sit over the content that scrolls beneath it;
- the run of items is recorded with the box's natural top, its height, its `top`
  inset, and how far it may be pushed: `containing_block_bottom − height − natural_top`,
  i.e. until its bottom reaches the bottom of the box around it.

**Scrolling only changes how far it is pushed.** `DisplayList::translate_y`
tracks the total scroll, computes the push
`clamp(scroll + top − natural_top, 0, limit)` for each sticky run, and applies only
the *change* in that push to the run's items. Everything else is translated by the
delta as before.

## Consequences

- Tests: `swiftforge-layout/tests/sticky.rs` (2 — a sticky box is not lifted by
  its inset and still takes its space in the flow; a relative box still moves) and
  `swiftforge-page/tests/sticky.rs` (3 — the box paints at its place before any
  scroll, it reaches the top of the viewport and covers its full height while the
  content above it scrolls away, and it leaves with its container once the
  container has scrolled past).
- No re-layout on scroll: sticky positions are arithmetic on the cached list.
- Paint order follows CSS: sticky above in-flow content, regardless of DOM order.

## Limits

- **`top` only.** A sticky box with a `bottom` inset does not stick from the
  bottom; horizontal stickiness (`left`/`right`) is not implemented, and the
  engine only scrolls vertically anyway.
- **The scrollport is the viewport.** Sticky positioning is relative to the page's
  single scrolling box; a sticky box inside an `overflow: auto` element sticks to
  the viewport, not to that element.
- **The containing block is the parent's content box**, not its padding box, so a
  sticky box can be pushed a padding's worth too far before it leaves.
- **No nested sticky.** A sticky box inside another sticky box paints with the
  outer one only.
- The sticky box's own `min-height`/`margin` are not part of its clamp: the limit
  uses the box's border-box height.
