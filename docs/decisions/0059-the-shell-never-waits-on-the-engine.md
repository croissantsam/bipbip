# 0059 — The shell never waits on the engine from the main thread

Status: accepted (2026-12-11). Built.

## Context

The ABI is thread-confined (ADR 0045) and the shell funnels every call onto one
serial thread (`EngineThread`). A synchronous call from the main thread waits on
an `NSCondition` until its job has run.

That was fine while a job was a cheap read. It is not fine for a frame: **a
frame is not a copy of a picture, it runs the page.** The engine runs the
document's `requestAnimationFrame` callbacks inside the render, and Speedometer's
"Start Test" advances one test step per animation frame. On this engine a step is
seconds of script — the suites take 2 to 52 s for three tests, and 86 to 99 % of
that is interpreter time (`docs/performance/suite-stage-budget.md`).

So the shell's click path did this on the main thread:

```
click  -> sf_page_click_navigation   (the page's handler, to its first await)
render -> sf_page_render_damage      (the next step of the benchmark, seconds)
```

`SFEngineThread.sync` held the main thread for the whole frame. The window did
not draw, the status line did not update, and a second click could not be
delivered. The user saw a Start button that "takes a long time to react"; the
button was fine, the main thread was busy.

## Decision

**The main thread asks for a frame; it never waits for one.**

1. **One frame job, off the main thread.** `Page.frameAsync` runs on
   `EngineThread` and does the whole frame in one job: paint (or copy after a
   load), read the damage, and copy each damaged rect into a compact buffer. The
   rects and the pixels still describe the same frame (ADR 0055 D6), because one
   job produces both. The answer lands on the main queue.
2. **The main thread only patches.** `PageSurfaceView.apply` copies the compact
   rows into the buffer on screen (one memcpy per rect, no engine call) or swaps
   in a whole-frame `Data`. No engine work happens while AppKit draws.
3. **One frame in flight.** A second ask while a frame runs is remembered, not
   queued: it runs when the first lands, and it is dropped if the page on screen
   changed (`frameGeneration`, bumped by a load and by a tab switch). A frame
   that cannot patch (no buffer of that size yet) is repeated as a whole copy.
4. **Input follows the same rule.** `clickAsync`, `keyAsync`,
   `setColorSchemeAsync` and the scroll job run on the engine thread and answer
   on the main queue. A click that asks for a link loads it in the completion.
5. **A wait that may be skipped is skipped, and a hover is queued.** `frameDue`
   and the idle poll use `trySync`: when the engine is busy they answer "nothing
   this beat" instead of waiting, and the next beat re-asks. A hover uses
   `pointerAsync`, so the pointer never waits and never loses a move: its answer
   (`:hover` and the link under it) lands on the main queue when the engine
   reaches it.
6. **The frame carries what the shell reads.** The title, the text runs, the
   node count and the display-item count travel with the frame, so presenting
   one does not make a second engine call that would queue behind it. A load also
   ends with one title read, so a tab that leaves the screen while its load
   finishes keeps its own title and the strip still names it.

## Consequences

- A frame that takes 20 s no longer freezes the window: the page is drawn when
  the frame lands, and input is delivered in engine order behind it.
- A click during that frame is queued behind the frame. It is not lost and it is
  not reordered against the page: the document only ever sees one order.
- The main thread does one memcpy per damaged rect, so the damage patch keeps its
  saving (ADR 0055 D5): a keystroke frame copies a band, not the surface.
- A frame can now be asked for from a display tick, a click, a key and a scroll
  at once; exactly one job runs and the others collapse into it.
- **A hover reads the line a moment later.** `Hovering a link names its URL`
  still holds, but the status line is filled when the engine answers the queued
  move, not inside `handleMouseMove`.

## Limits

- **Ordering.** Input still reaches the engine in the order the shell submitted
  it. A long frame therefore delays the click behind it — that is the cost of one
  serial engine thread, not a new freeze: the window keeps drawing and the click
  lands when its turn comes.
- **Still synchronous:** `runFind` (⌘F), `accessibilityJSON`, the download path
  and the load itself. They are not per-frame work, and the load already runs off
  the main thread; a find during a 20 s frame waits for it.
- **A load reads the accessibility tree before the frame that applies its
  viewport.** A window resized while a page loads therefore reads a tree one
  layout behind until the next tree read (a tab switch). The order keeps that
  read off the frame's queue.
- **A patch is copied out of the engine, not shared.** The renderer's shared
  memory path (ADR 0055 D5's follow-up) would remove that copy; this ADR keeps the
  copy and moves it off the main thread.
- **The damage buffer is one allocation per frame** (a `Data` the size of the
  damaged rects). A frame that changes the whole view allocates the whole surface,
  exactly as a full copy did.

## Gates

- `macos/SwiftForgeAppTests/MainThreadTests.swift::testAFrameIsQueuedAndNotAwaitedOnTheMainThread`
  holds the engine thread with the test's own job and asks for a frame: the call
  returns, the job stays queued, and the frame lands when the gate opens.
- `testAClickIsQueuedAndNotAwaitedOnTheMainThread` does the same for a click.
- `macos/SwiftForgeAppTests/TabsTests.swift::testHoveringALinkShowsItsURLInTheStatusLine`
  now waits for the queued hover's answer; the claim (the line names the link)
  is the same.
- The existing `TabsTests`, `ScrollFrameTests`, `EngineBridgeTests` and
  `DamageCostTests` pass unchanged: same pixels, same input behaviour.

## Files

| File | Change |
| --- | --- |
| `macos/Shell/EngineFrames.swift` | new: `EngineFrame`, `Page.frameAsync`, the one-job capture |
| `macos/Shell/PageAsync.swift` | new: `clickAsync`, `keyAsync`, `setVisibleAsync`, `setColorSchemeAsync` |
| `macos/Shell/BrowserViewController+Frames.swift` | new: `renderCurrentPage`, `presentCurrentFrame`, `refreshTitle`, `writeDump` |
| `macos/Shell/EngineBridge.swift` | `frameDue`/`pointer` use `trySync`; the handle is readable by the extensions |
| `macos/Shell/PageSurfaceView.swift` | `apply(_:)` patches or swaps the main-thread buffer |
| `macos/Shell/BrowserViewController.swift` | frame state, generation bumps, async key path, reordered load completion |
| `macos/Shell/BrowserViewController+Input.swift` | async click and scroll |
