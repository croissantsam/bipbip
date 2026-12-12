# 0081 — Web Animations get their own crate

Status: proposed (2026-12-12). Implemented: `element.animate()`, `element.getAnimations()`
and `document.getAnimations()`, the animation model in
`swiftforge-web-animations`, the sampled value in the cascade, and the test that
an animation reaches its end value after its duration. Not implemented:
`Animation.currentTime`, `effect`, `finished`, `onfinish`, `KeyframeEffect`,
composite operations, and a document timeline object.

## Context

`parity.md` 3.5 listed the Web Animations API as missing: no `animate()`, no
`getAnimations()`. The engine already moves values over time in two places: CSS
transitions (`swiftforge-css/src/transition.rs`) and `@keyframes`. Both live in
the style engine and both read one clock (`swiftforge_css::anim_time`). A page's
own animation is a third source of moving values, and rule 7 says a new API
family gets a crate of its own: `swiftforge-css` must not grow a dependency on
the page's object model, and the page host must not grow the animation model.

## Decision

**The animation model is its own crate, `swiftforge-web-animations`, and the
cascade receives its sampled values as a plain list.**

- The crate owns: keyframes (`offset` plus parsed CSS values), timing
  (`duration`, `delay`, `iterations`, `fill`, `easing`), play state
  (`running`/`paused`/`finished`), and the playhead. It depends on
  `swiftforge-dom` for `NodeId` and on `swiftforge-css` for the `Value` type,
  `interpolate` and `easing_curve`. It names no document, no interpreter, no
  host, and no event: nothing in it can run page script.
- The records are per thread, keyed by `docKey` and node, like the modal
  dialog's record (`swiftforge-webapi/src/dom/dialog.rs`) and the open
  popover's. One page runs on the thread that made it.
- The binding lives in `swiftforge-webapi/src/context/context_impl/animations.rs`.
  It reads the page's keyframe array into `Keyframe`s (each property text goes
  through `swiftforge_css::parse_value`), reads the options object, and answers
  an animation object whose `playState` is a live accessor over the crate.
- The page samples the crate once per frame, before the cascade:
  `swiftforge_web_animations::tick(clock)` answers `node → [(property, value)]`,
  and the page hands that to `swiftforge_css::set_animation_overrides`. The
  cascade applies those values at the end of each element's style, after
  transitions: CSS puts the animation origin above the author's declarations.
- The clock is the one the style engine already has: the frame clock, or the
  value a test pins with `swiftforge_css::set_anim_time_override`. The page asks
  for it with `swiftforge_css::animation_clock_ms`.
- A frame with an animated value present takes the full cascade: the style
  cache's inputs cannot see a value the page wrote outside the document. The
  page queues the next animation frame while
  `swiftforge_web_animations::has_running()` answers `true`.

## Consequences

- `swiftforge-css` exposes three things it kept private: `interpolate`,
  `easing_curve` (the `@keyframes` easing) and `animation_clock_ms`. They are
  the style engine's own rules, not a new family.
- The test is
  `swiftforge-page/tests/animations.rs::an_animation_reaches_its_end_value_after_its_duration`:
  it pins the clock, animates a box's `width` from 10 px to 100 px over 100 ms
  with `fill: 'forwards'`, and checks the painted width at the start, halfway
  and after the end, plus `getAnimations()` and `playState`.
- **Limits, stated.** No `Animation.finished` promise, `onfinish` or
  `oncancel`, no `currentTime`/`playbackRate`, no `KeyframeEffect`, no
  composite `add`/`accumulate`, no implicit keyframe offsets beyond an even
  spread, no `Animation` returned by `getAnimations()` for CSS transitions or
  `@keyframes` animations, and a paused or finished animation keeps its value
  only while the page keeps drawing frames.
- Crate size: one family, two files. The map row in
  `docs/engineering/crate-map.md` names it.
