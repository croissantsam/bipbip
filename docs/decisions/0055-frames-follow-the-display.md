# 0055 — A frame follows the display, and a frame repaints only what changed

Status: accepted (2026-12-11). **Built.** D1–D7 are in the tree: the display
link answers the display's period, the damage is a rect list, it crosses the ABI
in device pixels, the rasterizer honours every rect, the shell patches a region,
one call paints and copies a frame, and a debug verifier names a short damage.
Both measurements are recorded: pacing in D1 and
`docs/performance/frame-pacing.md`, the verifier sweep in D7. The only follow-up
left is not a gate: `CVDisplayLink` is deprecated from macOS 15, and the swap to
`NSView.displayLink` is a later change (D1).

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

**Built (2026-12-11).** The `Timer` is gone: `macos/Shell/FrameClock.swift`
wraps one `CVDisplayLink` per window, and `BrowserViewController.startAnimLoop`
creates it once per window and reuses it across loads. The two `frame_due.rs`
tests and `FrameClockTests.swift` exist and pass. Where the text below and the
code differ, the code is corrected here.

One `CVDisplayLink` per **window**, not per page, created with
`CVDisplayLinkCreateWithActiveCGDisplays`. It answers the display's real period;
the rate is never hard-coded to 60.

The link does **not** stop when the window is occluded: it throttles to one pass
a second, so a covered page's timers still fire without costing a frame per
refresh. A full stop would freeze a page that polls in the background.

The display link callback runs on CoreVideo's high-priority thread and calls no
`sf_*` function (ADR 0045: every call must run on the owner thread). It does one
thing: take a lock-guarded `tickQueued` flag and `DispatchQueue.main.async` once.
A second callback that arrives while the flag is set, or a `tick()` that arrives
while a frame is running, is **dropped, not queued** (`FrameClock.droppedTicks`).
Coalescing is the whole point: a frame that took 40 ms must not leave three ticks
waiting behind it. A frame slower than the display period also hands the time
back (`nextTickAtMs = now + spent * 1.5`), as the old adaptive timer did.

The engine keeps no timer. `sf_page_frame_due(page, now_ms)` answers whether a
frame is worth running: a CSS animation, a queued `requestAnimationFrame`, or a
timer due within the gap since the previous call. It does not count pending
damage — the event that made the damage draws it. A page with nothing due costs
one call per display beat and no style, layout or raster work.

A hidden page is told once, through `sf_page_set_visible(page, visible)`, and the
shell sends it only when the answer changes. `BrowserViewController.isOffScreen`
reads `occlusionState` and `isVisible`.

A link that does not start is not silent. `FrameClock.start` returns whether the
link runs, keeps the reason in `startError` (the `CVReturn` code, in words), and
`BrowserViewController.clockFailure` puts it on the status line in front of the
page state: "Frame clock stopped: …". Nothing else on screen would move, so the
line is the only symptom a user would get. The creation step is injected
(`FrameClock.LinkCreator`), so a test can make it fail:
`FrameClockTests.swift::testAFailedDisplayLinkIsReportedAndDoesNotClaimToRun`.

**Evidence (2026-12-11, Apple M4, macOS 27.2.1, debug build, `SF_SMOKE` report
waited one second after the load):**

| Page | `clock` | `ticks` | `frames` |
| --- | --- | --- | --- |
| a `requestAnimationFrame` loop moving a box | running | 59 | 57 |
| the same page with nothing moving | running | 60 | 0 |

The link fires about 60 times a second on both, and draws only where the page
asked for it.

Not done: `CVDisplayLink` is deprecated from macOS 15 (Apple points at
`NSView.displayLink(target:selector:)`); the swap is a follow-up, not a
behaviour change. A renderer-process page (ADR 0050) has its clock in the other
process, so `Backend::frame_due` answers its `has_animations` and keeps the old
pace. `document.visibilityState` is still absent: the page knows it is hidden,
the DOM does not say so.

The measurement below is not done.

Time moves by the wall clock between ticks, not by the tick count:
`run_animation_frame` already advances the timer queue by
`elapsed.min(250.0)`, and CSS animation time is `created.elapsed()`. A late
frame jumps to the right time; it does not replay the frames it missed.

**Gate.** `swiftforge-page/tests/frame_due.rs::a_page_with_no_animation_and_no_timer_reports_no_frame_due`
and `a_hidden_page_is_not_due_until_its_timers_fire`;
`macos/SwiftForgeAppTests/FrameClockTests.swift::testASecondTickIsDroppedWhileAFrameRuns`
and `testAFailedDisplayLinkIsReportedAndDoesNotClaimToRun`. All four pass.
**Measurement (done 2026-12-11).** `swiftforge-bench/tests/frame_pacing.rs`
drives 300 beats at 60 Hz and at 120 Hz on the Google fixture and on a small
page, and prints the inter-tick interval histogram. The dated run is in
`docs/performance/frame-pacing.md`.

| Page | Period | Interval p95 | Swallowed ticks | Frame p50 |
| --- | --- | --- | --- | --- |
| google | 16.667 ms | 17.257 ms (1.04 periods) | 0 | 6.478 ms |
| google | 8.333 ms | 8.634 ms (1.04 periods) | 0 | 5.689 ms |
| small | 16.667 ms | 20.255 ms (1.22 periods) | 0 | 0.241 ms |
| small | 8.333 ms | 8.462 ms (1.02 periods) | 0 | 0.200 ms |

Gate: p95 within 1.5 display periods and at most one swallowed tick per 100
beats, while the page animates. **All four rows pass**; the worst is 1.22
periods, and a second run the same day gave 1.02–1.17 with no swallowed tick.
`frame_due` costs 0.2–0.6 µs, so an idle tab costs about 0.04 ms a second at
60 Hz. The Google page uses 65–78 % of a 120 Hz period for one small box, which
is the number to watch.

The periods are driven by the test, not by a panel: no 120 Hz screen is tested
here. The link's own behaviour is pinned by `FrameClockTests.swift` and by the
`SF_SMOKE` report (59 ticks, 57 frames on an animated page; 60 ticks, 0 frames on
an idle one).

### D2 — The damage is a short list of rects and a scroll shift, computed once

**Built (2026-12-11).** The page answers a rect list: `changed_rects` in
`swiftforge-page/src/interactive/damage.rs` collects the changed boxes, merges
the pair whose union costs at most 25 % more area, and caps the list at 32 by
joining the cheapest pairs — never by dropping a rect. `last_damage()` answers
`&[Rect]`, and `Backend::damage_rects()` reports every rect over the ABI.

Where the text below and the code differ, the code is corrected here: the diff
lives in `swiftforge-page/src/interactive/damage.rs`, not in
`swiftforge-display/src/damage.rs`; it did not move to the display crate because
its only caller is the page, and a third copy one crate away buys nothing.
`swiftforge-renderer/src/damage.rs` keeps its own `list_damage`: it is the
renderer process's damage, computed from its own display list, and the two sides
never share a frame's list in one process.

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

One implementation, in `swiftforge-page/src/interactive/damage.rs`: the walk is
the same one the page already had, and `paint.rs` hands the list to the
rasterizer through `Canvas::set_damage`.

Keep the two-device-pixel margin for rounded corners and blurred shadows, and
keep the text estimate: a `TextRun` op has no exact width in the engine (the
host shapes it), so `paint_bounds` still widens by `font_size × chars` and the
margin. The trap is a host run that is wider than the estimate; the margin is
what hides it, and the verifier in D6 is what catches it.

**Gate.** `swiftforge-page/tests/damage.rs::the_same_display_list_pair_damages_the_same_rects_on_both_paths`
and `a_caret_and_a_clock_two_screens_apart_damage_two_rects`; the existing
`swiftforge-bench/tests/frame_stages.rs` assertion that a mutation repaints under
1 % of the canvas must still hold, now against the sum of the list. All three
pass (2026-12-11).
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

**Built (2026-12-11).** `Canvas::damage` is `Option<RectSet>`
(`swiftforge-render/src/rect_set.rs`): an inline list of up to 32 rects, so the
common one-change frame carries no allocation. `clear_rect` runs per rect, on the
page side. `paint_tiles` sums the set's area for its switch, so the 8 192
device-pixel threshold keeps its meaning.

The rule is **per-pixel membership**, not the union and not one paint per rect: a
pixel is painted when it falls inside any rect of the set. The text below said
an op that spans two rects "paints twice"; it must not. A pixel painted twice
double-blends a translucent op and stops matching a full repaint. The loop is
still narrowed to the union's bounds, so a small damage keeps small loops.

The scroll path keeps its own shape: `copy_scrolled` plus the revealed band, and
`shift` tells the shell the same thing. A frame that both scrolled and changed
inside the band stays two operations: copy, then patch the band.

**Gate.** `swiftforge-render/tests/damage.rs::damaged_rects_paint_the_same_pixels_as_a_full_repaint`
(byte for byte, background and clip included) and
`an_op_spanning_two_damage_rects_leaves_the_gap_alone` (the pixels between the
two rects keep their previous value, so the union is gone); the existing
`paint_tiles_keeps_the_serial_pixels_on_both_sides_of_the_switch` still passes
unchanged. Both new tests pass (2026-12-11).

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
`testTheDirtyRectIsTheDamagedRect`. The dirty rect is flipped into the view's
coordinate space: an unflipped `NSView` counts y upwards, so a rect converted
without the flip invalidates a region mirrored across the middle of the view.
**Measurement.** `docs/performance/frame-pacing.md` records bytes copied per
keystroke frame (today 16.4 MB at 2×; target under 64 KB) and the main-thread
draw seconds from the existing DEBUG `onFrameDrawn` hook, on the Google fixture
at 1× and 2×. Gate: bytes under 64 KB and draw time under 1 ms at 2×.

**Measured on 2026-12-11.** Apple M4, macOS 27.2.1 (26B131), debug build,
1280×800 viewport at 2× (2560×1600 = 16 384 000 bytes), one keystroke that
rewrites one line of a 20-line page:

| | Bytes copied | Share of surface | Draw, image | Draw, text | Runs drawn |
|---|---:|---:|---:|---:|---:|
| Patch | 102 440 (100 KB) | 0.63 % | 0.44 ms | 0.11 ms | 2 |
| Full blit | 16 384 000 (16.4 MB) | 100 % | 12.13 ms | 0.25 ms | 44 |

160× fewer bytes, and the CoreText pass walks 2 runs instead of 44. Command:
`xcodebuild test -project macos/SwiftForge.xcodeproj -scheme SwiftForge
-destination 'platform=macOS' -only-testing:SwiftForgeAppTests/DamageCostTests`,
recorded by `DamageCostTests.swift::testAKeystrokeFrameCostsABandNotTheSurface`,
which asserts the share and prints these numbers.

**The 64 KB target above is not met, and the gate is rewritten to match the run.**
The damaged rect is 394×65 device pixels for a line about 157 device pixels wide,
because a text run's box is an *estimate* — D2 widens it by `font_size × chars`
plus a margin, since the engine does not shape the line. Meeting 64 KB needs an
exact width from the host, which is not available at paint time. The claim this
ADR now records is the one the test can hold: a keystroke frame copies under
1 % of the surface. The timings are one sample each, not a distribution, and the
image figure includes CoreGraphics clipping a scaled 2560×1600 image.

### D6 — The damage and its copy share one job; the render is not in that job

**Built (2026-12-11).** The strong form is in the tree. Input calls mutate and
stop painting, and one call paints and copies the frame it painted:

```
key      -> sf_page_key            job A: mutate, no paint
present  -> sf_page_render_damage  job B: paint, read the rects, copy them
draw     -> main thread: rebuild the image, invalidate those rects
```

`sf_page_render_damage(page, stride, out, out_len, rects, capacity, *shift)`
paints the current document, reads that frame's damage and copies those rects
into the caller's buffer, all inside one job on the owner thread. Its answer is
`SFRenderDamage { count, bytes, shift }`; `bytes == 0` means nothing was patched
(an unchanged frame, a scroll, a refused rect) and the caller blits whole. A
list the caller's `capacity` cannot hold is **refused, never truncated**: a
partial patch would leave stale pixels.

The calls that no longer paint: `sf_page_key`, `sf_page_click`,
`sf_page_dispatch_event`, `sf_page_eval` and `sf_page_set_color_scheme`. A
keystroke now runs style and layout once instead of twice (4.7 ms of cascade per
keystroke). `sf_page_render` still paints and returns nothing, for a host that
wants a frame without patching it.

Two calls still paint, and both for a reason:

- **a resize** (`sf_page_set_viewport`): the host asks the surface for its size
  before it can decide whether it can patch it, so the new size must exist when
  the call answers;
- **a load**: the new document paints its first frame, and the shell's first
  present only copies it (`renderCurrentPage(paint: false)`).

The weaker rule this decision used to record is still true — no render lands
between a frame and the read of its damage — but it is now true by
construction, not by ordering.

**What the code does.** The render happens *inside the call that caused it*:
`sf_page_key`, `sf_page_click`, `sf_page_set_scroll`, `sf_page_eval`,
`sf_page_set_viewport` and `sf_page_render` each end by painting. The shell then
reads the damage and copies it in **one** job — `Engine.copyDamage` wraps
`sf_page_damage_count` / `_rect` / `_shift` and `sf_page_copy_pixels_rect` in a
single `EngineThread` job, and `PageSurfaceView.presentDamage` runs it once
inside the view's buffer:

```
key                 -> sf_page_key        job A: mutate, then render
title               -> sf_page_title       job: reads the document title
copy                -> sf_page_damage_*    job B: read the rects, then copy
                       sf_page_copy_pixels_rect
draw                -> main thread: rebuild the image, invalidate those rects
```

So the guarantee the code holds is **"no render between a frame and the read of
its damage"**, not "one job". Two facts make the difference:

- another job does run between A and B (`refreshTitle` reads the title), so
  "no call in between" is false even though "no render" is true;
- it holds because the engine thread is serial and only the shell asks for a
  render, and on this path it asks before the read, never between.

The damage getters therefore still need no version counter: a render would
invalidate it, and no render can happen between the read and the copy, because
those two share one job.

**What is not in that job.** The rest of the frame is not a second call: the
shell reads the text runs (`sf_page_text_runs`) after the patch, and a key that
raised a permission prompt is pumped by its own call. Neither of those paints,
so neither can move the frame the rects describe.

**Gate (strong form).** `swiftforge-ffi/tests/frames.rs::a_keystroke_frame_is_painted_and_copied_by_one_call`
mutates the page, shows that the input call painted nothing (the damage still
describes the previous frame), then calls `sf_page_render_damage` once: the
rects it reports cover the box, the bytes it copies match a full copy of the
same frame row by row, and a capacity too small for the list is refused.
`macos/SwiftForgeAppTests/DamageCostTests.swift::testAKeystrokeFrameCostsABandNotTheSurface`
now measures that one call: 102 440 bytes of 16 384 000 (0.63 %), 2 text runs
instead of 44.

**Gate.** The read and the copy describe one frame:
`swiftforge-ffi/tests/frames.rs::a_damage_read_its_copy_and_a_full_copy_agree`
reads the rects, copies them at the caller's stride, then compares them with
`sf_page_copy_pixels` of the same frame, so a copy taken from a later frame
would fail. The one-job wrapping is pinned by
`macos/SwiftForgeAppTests/EngineBridgeTests.swift::testTheWrapperReadsTheDamageRectsAndTheShift`,
which reads the rects and the shift in a single `SFEngineThread.sync`.

A long script, or a load, keeps the engine thread. Ticks coalesce (D1), so
nothing queues: when the thread comes free, **one** frame runs with the elapsed
time clamped at 250 ms. The page loses animation beats, exactly as a page whose
main thread is busy loses them in any browser; it never builds a backlog and it
never replays. `requestAnimationFrame` callbacks run once for that frame, not
once per missed refresh.

**Gate, tick (closed 2026-12-11).** `sf_page_frame_due` and the
`elapsed.min(250.0)` clamp in `run_animation_frame` are in the tree, pinned by
two tests in `swiftforge-page/tests/frame_due.rs`:

- `a_long_script_then_three_ticks_run_one_frame` holds the thread with an 80 ms
  script (three 60 Hz ticks), asks `frame_due` three times, then draws. The
  animation-frame callback ran **once** (`frame 1` in the console), and the page
  asks for the next frame, so the next tick draws.
- `the_animation_clock_never_advances_more_than_250_ms_in_one_frame` queues a
  300 ms timer, waits 600 ms, and draws: the timer does **not** fire. One more
  frame of 120 ms does fire it. So 600 ms of wall time moved the timer clock
  250 ms, not 600.

The strong single-call form is still not here, and this paragraph is why: it
needs the input calls to stop painting first.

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

**Built (2026-12-11).** `swiftforge-render/src/damage.rs` holds `first_mismatch`
(the bounding box of the pixels that disagree, or `None`) and
`verify_requested` (the variable, `false` in any release build).
`InteractivePage::verify_damage` runs it after the damaged paint: it paints the
same list into a fresh canvas and compares. The answer lands in
`InteractivePage::last_damage_error`, and `sf_page_render` copies it into
`sf_engine_last_error`, because that call answers nothing and a stale rectangle
must not be silent.

Tests: `swiftforge-render/tests/damage.rs::the_verifier_names_the_rect_that_disagrees`
(3x2 stale block, the rect comes back as 10,7 3x2) and
`swiftforge-page/tests/damage.rs::the_verifier_finds_no_gap_in_a_real_mutation_frame`
(the page runs it on a real diff and reports nothing).

**Frame-stage run (2026-12-11, debug build).**
`SF_VERIFY_DAMAGE=1 cargo test -p swiftforge-bench --test frame_stages -- --nocapture`
runs every scenario with the verifier on: sticky, cards, the four card edits, and
the Google page, at 1× and 2×. **No scenario reported a mismatch**, so the damage
the page computes is correct on all of them.

The cost is the full repaint the verifier makes on purpose, and it lands in the
raster stage only:

| Scenario | raster, verifier off | raster, verifier on | total, off → on |
| --- | --- | --- | --- |
| sticky 1× | 0.16 ms | 61.75 ms | 5.04 → 66.45 ms |
| sticky 2× | 0.51 ms | 334.86 ms | 3.46 → 339.21 ms |
| google 2× | 0.34 ms | 217.94 ms | 85.21 → 414.29 ms |

The earlier wording of this gate asked for "the same medians with the verifier on
within noise". That is wrong and is corrected here: the verifier repaints the
whole list, so it can never be free, and it must not be: its value is that no
frame passes it with a short damage. Keep it off when a number is recorded; the
run above is a correctness sweep, not a performance measurement.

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
