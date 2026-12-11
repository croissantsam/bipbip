# 0055 — A frame follows the display, and a frame repaints only what changed

Status: proposed (2026-12-11).

## Context

The engine already knows how to paint one region. A mutation frame is diffed
against the previous display list (`swiftforge-page/src/interactive/paint.rs`,
`changed_region`), the canvas is clipped to that region (`Canvas::damage`), the
page is reset to its background only inside it (`clear_rect`), and the damage
rect is published by `InteractivePage::last_damage()`. The frame-stage log
records what that costs on a real page: a 42×22 device-pixel band and 0.02 ms of
raster, against 4.7 ms for the same frame's cascade.

The renderer process already computes a *better* damage than the page does.
`swiftforge-renderer/src/damage.rs` (`list_damage`) trims the unchanged head and
tail, emits up to 32 merged rects, sends a scroll as one band plus a `shift`,
and falls back to the whole canvas when the change covers 60 % of it. It travels
to the browser in `Message::FrameShared { damage, shift }` and the session keeps
it (`swiftforge-browser/src/lifecycle.rs`, `last_damage() -> &[Rect]`). The
renderer tests pin it: `an_unchanged_repaint_damages_nothing`.

None of that reaches the screen. `grep -rn damage swiftforge-ffi/src` finds
nothing. The shell has no way to ask what changed, so:

- `sf_page_copy_pixels` copies the whole frame every time — 2560×1600×4 =
  16.4 MB at 2× for a 1280×800 viewport, per keystroke, per blink, per rAF.
- `PageSurfaceView.present` fills all of `w*h*4` into a new buffer, rebuilds a
  `CGImage` over it, and marks the whole view dirty.
- `PageSurfaceView.draw` draws the whole image and `drawText` walks every
  visible run. The `CTLine` cache keeps shaping cheap; the walk is not damage-
  aware, so a caret in one box costs every run on the page.
- The clock is a `Timer` (`macos/Shell/BrowserViewController.swift:765–787`):
  `1.0 / 60.0`, rescheduled at `max(1/60, elapsed * 1.5)`, skipped entirely for
  200 ms after a scroll. It is not aligned with the display, it does not know the
  display's rate (a 120 Hz ProMotion panel is driven at 60), and its backoff
  trades smoothness for cost without a measurement of either.

So the pixel work per frame is already small and the cost that is left is the
transfer, the text walk and the schedule. The damage exists on both paths and
stops at the boundary. This ADR moves it across, and puts the frame on the
display's clock.

## Decision

### D1 — The display owns the clock, the engine owns the deadline

One `CVDisplayLink` per **window**, not per page. It starts when the window is
visible and not occluded, stops on `occlusionState` losing `.visible`, and stays
stopped for a background tab. It answers the display's real period; the rate is
never hard-coded to 60.

The display link callback runs on CoreVideo's high-priority thread and calls no
`sf_*` function (ADR 0045: every call must run on the owner thread). It does one
thing: set a `tickPending` flag and wake `EngineThread`. A second callback that
arrives while `tickPending` is set, or while a frame is running, is **dropped,
not queued**. Coalescing is the whole point: a frame that took 40 ms must not
leave three ticks waiting behind it.

The engine keeps no timer. `sf_page_frame_due(page, now_ms)` answers whether a
frame is worth running — an animation, a timer that is due, a `pending` damage,
or a queued `requestAnimationFrame`. A hidden page therefore costs one boolean
per display beat, and no layout.

Time moves by the wall clock between ticks, not by the tick count:
`run_animation_frame` already advances the timer queue by
`elapsed.min(250.0)`, and CSS animation time is `created.elapsed()`. A late
frame jumps to the right time; it does not replay the frames it missed.

**Gate.** `swiftforge-page/tests/frame_due.rs::a_page_with_no_animation_and_no_timer_reports_no_frame_due`
and `a_hidden_page_is_not_due_until_its_timers_fire`; `macos/SwiftForgeAppTests/FrameClockTests.swift::testASecondTickIsDroppedWhileAFrameRuns`.
**Measurement.** A new `swiftforge-bench/tests/frame_pacing.rs` prints the
inter-tick interval histogram for a 60 Hz and a 120 Hz display, recorded in
`docs/performance/frame-pacing.md`. Gate: p95 within 1.5 display periods, and at
most one dropped tick per 100 beats while the page animates.

### D2 — The damage is a short list of rects and a scroll shift, computed once

Chosen representation: **a rect list (≤ 32 after merging), plus `shift: i32`, or
one full-viewport rect**. This is the policy `list_damage` already implements; it
is not a new format.

Rejected in this decision:

- **One union rect.** That is what `changed_region` returns today. A caret at
  the top and a clock at the bottom of a page would repaint the band between
  them — the whole viewport in the common case. The frame-stage log shows a
  single change is under 1 % of the canvas; a union throws that away as soon as
  there are two changes.
- **Per-layer damage.** There are no layers. `swiftforge-display` has a flat
  ordered display list and no layer or stacking-context type, so "layer damage"
  would name a structure that does not exist.
- **A tile mask (1 bit per 64×64 tile).** More bytes over the ABI per frame than
  32 rects, and the raster is already tile-aware for the parallel path. Worth
  revisiting when the damage list is routinely long.

One implementation, in a new `swiftforge-display/src/damage.rs`: the display
list and `Rect` live in that crate, and the page and the renderer must agree on
what changed. `swiftforge-renderer/src/damage.rs` (429 lines) keeps only the
conversion to `swiftforge_ipc::Rect` (i32/u32) and loses its own copy of the
diff. `changed_region` in `paint.rs` stops unioning and answers the same list;
`InteractivePage::last_damage()` becomes `-> &[Rect]`.

Keep the two-device-pixel margin for rounded corners and blurred shadows, and
keep the text estimate: a `TextRun` op has no exact width in the engine (the
host shapes it), so `paint_bounds` still widens by `font_size × chars` and the
margin. The trap is a host run that is wider than the estimate; the margin is
what hides it, and the verifier in D6 is what catches it.

**Gate.** `swiftforge-page/tests/damage.rs::the_same_display_list_pair_damages_the_same_rects_on_both_paths`
and `a_caret_and_a_clock_two_screens_apart_damage_two_rects`; the existing
`swiftforge-bench/tests/frame_stages.rs` assertion that a mutation repaints under
1 % of the canvas must still hold, now against the sum of the list.
**Measurement.** The frame-stage log gains a `damage rects` column (count and
covered area) per scenario. Gate: the Google fixture's 10-frame median stays
under 1 % covered, and no scenario emits more than 32 rects.

### D3 — The damage crosses the ABI in device pixels

New `#[repr(C)]` type and five calls. Device pixels, i32/u32, the same shape as
`swiftforge_ipc::Rect`, so the remote path reads the session's rects without a
conversion:

```c
typedef struct SFRect { int32_t x, y; uint32_t width, height; } SFRect;

size_t   sf_page_damage_count(const SFPage *page);              /* 0 = identical */
SFStatus sf_page_damage_rect(const SFPage *page, size_t index, SFRect *out);
int32_t  sf_page_damage_shift(const SFPage *page);              /* scroll, device px */
size_t   sf_page_copy_pixels_rect(SFPage *page, int32_t x, int32_t y,
                                  uint32_t w, uint32_t h, size_t stride,
                                  uint8_t *out, size_t out_len);
bool     sf_page_frame_due(SFPage *page, double now_ms);
```

`sf_page_copy_pixels_rect` copies the rows of one rect into the caller's buffer
at `stride`, so the shell patches one region and keeps the rest of its buffer.
`out` points at the **first row of the rect**, not at the frame: the rect's
position is not applied, so the caller passes `frame + y * stride + x * 4`.
Passing the frame's base pointer puts the rect in the top-left corner, which
looks like a frame that never updated.

Reading the damage and copying the pixels is **one call**, not one per rect:
`sf_page_damage_count`/`_rect`/`_shift` and the copy run inside one engine job
(see D6), because a rect read in one job and copied in the next can describe a
frame that no longer exists.

`sf_page_damage_*` describes the **last rendered** frame. The shell must read it
in the same engine job as the render that produced it (D6); anything else can
see the previous frame's damage. A caller that is unsure copies the whole frame
— that path stays, and is the conservative one.

`Backend` gains one method per call (ADR 0046): the local side reads
`InteractivePage`, the remote side reads `Session::last_damage()`. The session
keeps the rects and **drops the shift today** (`swiftforge-browser/src/pump.rs`
stores `damage` alone), so it must keep `shift` and answer it; without that, a
scroll frame reaches the shell as a patch over the revealed band with the pixels
still at the old offset, which is a torn frame. `sf_engine_create` and the
status codes do not change.
`./scripts/build-engine.sh` regenerates `swiftforge_ffi.h` and the header is
committed with the change.

**Gate.** `swiftforge-ffi/tests/frames.rs::a_damage_rect_crosses_the_abi_in_device_pixels`,
`an_unchanged_frame_reports_zero_rects`, and
`a_rect_copy_lands_on_the_stride_the_caller_asked_for`;
`macos/SwiftForgeAppTests/EngineBridgeTests.swift::testTheWrapperReadsTheDamageRectsAndTheShift`.

### D4 — The rasterizer consumes a rect list

`Canvas::damage` becomes `Option<RectSet>` — a small inline list with a
single-rect fast path, so the common one-change frame carries no allocation.
`clear_rect` runs per rect; the paint walk tests each op against the set and
paints it once per rect it intersects (an op that spans two rects paints twice;
that is correct and cheaper than the union). `paint_tiles` sums the set's area
for its switch, so the 8 192 device-pixel threshold keeps its meaning.

The scroll path keeps its own shape: `copy_scrolled` plus the revealed band, and
`shift` tells the shell the same thing. A frame that both scrolled and changed
inside the band stays two operations: copy, then patch the band.

**Gate.** `swiftforge-render/tests/damage.rs::damaged_rects_paint_the_same_pixels_as_a_full_repaint`
(byte for byte, background and clip included) and
`an_op_that_spans_two_damage_rects_paints_the_same_pixels_twice`; the existing
`paint_tiles_keeps_the_serial_pixels_on_both_sides_of_the_switch` must still
pass unchanged.

### D5 — The shell patches a region into the buffer it already shows

Full frame: alternate buffers and rebuild the `CGImage`, as today.
Damage frame: patch the **current** buffer in place, on the main thread only,
for each rect through `sf_page_copy_pixels_rect`, then rebuild the `CGImage`
over the same `Data` (no copy happens) and mark only the damaged rects with
`setNeedsDisplay(_:)`. `draw` clips to `dirtyRect` before drawing the image, and
`drawText` draws only the runs whose box intersects `dirtyRect`.

The invariant that makes in-place patch safe: the displayed buffer is mutated
only on the main thread, and the image is rebuilt in the same call before the
next draw. A scroll frame copies the shifted buffer (`shift`) and patches the
revealed band, so it uses the same path.

This removes the 16.4 MB copy and the full CoreText walk per change. The next
step — a `CALayer` whose contents is an `IOSurface` shared with the renderer, so
the copy disappears — is named here and not decided here: it needs the shared
frames of the remote path to reach the shell, which is its own ADR.

**Gate.** `ScrollFrameTests.swift::testAPatchedFrameMatchesAFullBlitAtTheSameOffset`
(a sibling of `testDamagedScrollFramesMatchAFullRepaint`, byte for byte) and
`testTheDirtyRectIsTheDamagedRect`.
**Measurement.** `docs/performance/frame-pacing.md` records bytes copied per
keystroke frame (today 16.4 MB at 2×; target under 64 KB) and the main-thread
draw seconds from the existing DEBUG `onFrameDrawn` hook, on the Google fixture
at 1× and 2×. Gate: bytes under 64 KB and draw time under 1 ms at 2×.

### D6 — One frame is one engine job, and `sf_page_render` keeps its contract

`sf_page_render` stays exactly as it is: render, then pump permission prompts,
no return value. The ABI does not fork; the ordering is what changes. The shell
runs one job on `EngineThread`:

```
tick  -> sf_page_frame_due(page, now) ? sf_page_render(page)
      -> one job: damage_count / damage_rect(i) / damage_shift,
                  then sf_page_copy_pixels_rect(...) per rect
      -> hand the rects and the filled rows to the main thread for D5
```

The shell reaches that job through one wrapper call (`Engine.copyDamage`),
which reads the rects and patches the view's buffer before it returns. Splitting
it into a read followed by a copy is the trap: the second call is a second job,
and the damage can already describe the next frame.

Because the render and its damage read are in one job, no other call can replace
the damage between them, and the getters need no version counter.

A long script, or a load, keeps the engine thread. Ticks coalesce (D1), so
nothing queues: when the thread comes free, **one** frame runs with the elapsed
time clamped at 250 ms. The page loses animation beats, exactly as a page whose
main thread is busy loses them in any browser; it never builds a backlog and it
never replays. `requestAnimationFrame` callbacks run once for that frame, not
once per missed refresh.

**Gate.** `swiftforge-page/tests/frame_due.rs::a_long_script_then_three_ticks_run_one_frame`
and `the_animation_clock_never_advances_more_than_250_ms_in_one_frame`;
`swiftforge-ffi/tests/frames.rs::a_render_and_its_damage_read_stay_in_one_call_sequence`.

### D7 — A debug verifier makes a wrong rect loud

A wrong damage rect is a stale pixel: silent, and easy to ship. In debug builds
only, `SF_VERIFY_DAMAGE=1` makes the engine also repaint the full canvas and
compare it with the patched one, byte for byte, then fail the frame with the
first differing rect in the message. This is the same lever the raster oracle
uses (`swiftforge-oracle`), applied to damage. Release builds ignore the
variable, as `SF_RENDERER=in-process` is ignored.

**Gate.** `swiftforge-render/tests/damage.rs::the_verifier_names_the_rect_that_disagrees`
(the verifier is given a deliberately short rect and must report it), plus one
frame-stage run with the verifier on, at the same medians as with it off within
noise.

## Alternatives

- **Keep the `Timer` and tune its interval.** A timer cannot know the display
  period, cannot align to its beat, and drifts when the run loop is busy. The
  adaptive `elapsed * 1.5` backoff hides the cost instead of removing it, and
  nothing measures what it buys.
- **Put the clock in the engine.** The engine is thread-confined and headless
  (ADR 0045), so a background tick would be refused; a page with no window would
  still tick; and every test would need a clock it does not have.
- **Full-viewport invalidation with a measured threshold.** Repaint everything
  unless the damage is under some percentage: the percentage is a number nobody
  derives, and a keystroke in a text field would still pay 16 MB below the
  threshold. The 60 % fallback inside `list_damage` is kept, but it is a
  fallback, not the model.
- **Per-layer damage.** No layer tree exists to attach it to.
- **Blit straight from the renderer's shared memory.** The right end state, and
  the reason D5 names it; it needs the shell to map the renderer's surface,
  which is an ABI question of its own (and the in-process debug path has no
  shared memory at all).

## Consequences

- **Good.** The pixel work a change costs falls from a viewport to the rects
  that changed, on both the copy and the draw side. The frame follows the
  display's rate instead of a drifting timer. The two damage implementations
  become one, so the page and the renderer can no longer disagree about what a
  frame changed.
- **Cost.** Four new ABI calls and a header change; `Canvas::damage` becomes a
  list, which touches every paint op; the shell gets a patch path next to its
  full-blit path, which is a second way to be wrong.
- **Risk.** A short damage rect is silent — a stale rectangle on screen. The
  verifier (D7), the byte-for-byte comparison tests, and the one-job read (D6)
  are the three defences, and none of them is optional.
- **What this does not fix.** The cascade and layout still run for the whole
  document on every frame (the frame-stage log says so plainly); this ADR makes
  the *pixels* cheap, not the frame. A busy engine still delays a frame; it just
  no longer queues three.

## Files, current line counts, and where the code goes

| File | Lines | Change |
|---|---:|---|
| `swiftforge-page/src/interactive/paint.rs` | 987 | loses `changed_region`/`resync`/`tails_match`/`paint_bounds` (~180) to the display crate → ~800 |
| `swiftforge-display/src/damage.rs` | new | the diff, the merge, the scroll band → ~230 |
| `swiftforge-renderer/src/damage.rs` | 429 | keeps the `Rect` conversion only → ~60 |
| `swiftforge-renderer/src/renderer/frame.rs` | 233 | calls the shared diff, no behaviour change |
| `swiftforge-render/src/software.rs` | 265 | `damage: Option<RectSet>`, `clear_rect` per rect |
| `swiftforge-render/src/software/parallel.rs` | 145 | area from the set, threshold unchanged |
| `swiftforge-ffi/src/frame.rs` | new | `SFRect`, the four getters, the rect copy → ~140 |
| `swiftforge-ffi/src/lib.rs` | 540 | `SFRect` declaration, nothing else |
| `swiftforge-ffi/src/backend.rs` | 459 | one method per call → ~530 |
| `swiftforge-page/src/interactive.rs` | 493 | `last_damage` signature |
| `swiftforge-browser/src/lifecycle.rs` | 310 | a `shift` field and its accessor → ~318 |
| `swiftforge-browser/src/pump.rs` | 437 | stores the shift with the damage |
| `macos/Shell/FrameClock.swift` | new | the display link, coalescing, occlusion → ~120 |
| `macos/Shell/BrowserViewController.swift` | 894 | the `Timer` loop leaves (−30) → ~864 |
| `macos/Shell/EngineBridge.swift` | 798 | the new wrappers → ~838 |
| `macos/Shell/PageSurfaceView.swift` | 382 | patch mode, dirty-rect draw → ~500 |

No file passes 1000 lines. `ffi/src/page.rs` (729) is deliberately *not* the
home of the new calls: the frame is its own responsibility, and `page.rs` is
already the largest file in that crate.

## References

- ADR 0045 — a call from the wrong thread is refused.
- ADR 0046 — one backend per page, one body per operation.
- ADR 0041 — the shell queues during a load (why a tick must coalesce).
- `docs/performance/frame-stages.md` — a mutation frame's damage and raster cost.
- `rust/crates/swiftforge-renderer/src/damage.rs` — the policy this ADR adopts.
- `rust/crates/swiftforge-renderer/tests/process.rs::an_unchanged_repaint_damages_nothing`
  — the damage the browser already receives, and the test a shift case joins.
- `rust/crates/swiftforge-page/src/interactive/paint.rs` — the single-rect diff it replaces.
- `macos/SwiftForgeAppTests/ScrollFrameTests.swift` — the pixel-comparison
  harness the new tests extend.
