# 0024 — The `overflow: hidden` clip reaches the shell

Status: accepted (2026-12-03).

## Context

Decision 0023 clips paint in the display list and in the software canvas — which is
what the pixel tests measure. But the app does not draw its text with the software
renderer: the shell shapes and draws every run with CoreText, from a JSON list the
page exposes (`text_runs_json`). Those runs carried position, face, colour and text,
and nothing else — so text inside an `overflow: hidden` box was cropped in the tests
and spilled out of the box on screen. The engine was proving behaviour the shell did
not implement.

## Decision

**The clip travels as part of the run.** `swiftforge_render::TextRun` gained
`clip: Option<Rect>`, filled from the paint item the run came from, so a run inherits
exactly the clip decision 0023 computed for it (the padding box of the nearest
hidden ancestor, already intersected with any outer clip).

**The JSON exposes it**, as `[x, y, width, height]` in engine coordinates or `null`:

```
{"x":10,"y":30,"size":16,...,"text":"Hello","clip":[0,20,80,20]}
```

**The shell applies it.** `PageSurfaceView.drawText` clips the context per run,
inside the `saveGState`/`restoreGState` it already had. The view's context has its y
axis pointing up, so the engine's top-left rect is flipped into it:
`y = bounds.height − clip.maxY · sy`.

## Consequences

- Tests: `swiftforge-page/tests/text_clip.rs` (4 — a run inside a hidden box carries
  the box's clip, an unclipped page carries none, the JSON serializes
  `"clip":[...]` and `"clip":null`, and with padding the clip is the 120 x 60 padding
  box with the run starting inside it). The Swift side is covered by the app
  building (`build-app.sh`), which the change had to satisfy.
- The shell now honours a clip it used to drop, so the tests and the screen agree.

## Limits

- **The clip is tested in Rust and compiled in Swift, not observed on screen:** no
  screenshot of a clipped page in the app was taken.
- Only text is clipped in the shell. Backgrounds, borders, gradients and images come
  from the software canvas (`render_without_text`), which already honours the clip.
- ~~A rounded clip is still square~~ — fixed by decision 0025, which adds the radius
  to the run's clip (a fifth JSON number) and clips CoreText with a rounded path.
- Selection and hit testing keep using the unclipped rects: a run scrolled out of a
  hidden box can still be selected there.
