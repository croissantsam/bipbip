# Frame pacing — the inter-tick interval at 60 Hz and 120 Hz

Dated log of `rust/crates/swiftforge-bench/tests/frame_pacing.rs`. The test drives
the engine the way a display link does: one beat per period, ask
`InteractivePage::frame_due(now_ms)`, draw when the answer is yes. It records the
interval between two beats, how each interval compares with the period, and the
beats whose frame ran past the next refresh.

**The periods are driven by the test, not by a panel.** A machine has one display;
this measures the engine's pacing, not the panel's. A real 120 Hz screen is not
tested here.

```sh
cargo test -p swiftforge-bench --release --test frame_pacing -- --nocapture
```

## 2026-12-11 — Apple M4, macOS 27.2.1 (26B131), release profile

Two documents, 300 beats each:

- **google** — the real Google home page (`google_home.html`, 287 KB of markup,
  inline scripts off), with one fixed box whose colour a `requestAnimationFrame`
  loop toggles. A frame is a real mutation frame of about 8×20 px.
- **small** — a paragraph and the same fixed box. It separates "the clock keeps
  time" from "this document is too slow for this period".

| Page | Period | Beats | Frames | Interval p50 | Interval p95 | ≤0.5p | 0.5–1p | 1–1.5p | >1.5p | Swallowed ticks | `frame_due` p50 | Frame p50 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| google | 16.667 ms (60 Hz) | 300 | 300 | 16.665 ms (1.00) | 17.257 ms (**1.04**) | 0 | 153 | 146 | 0 | 0 (0.0 / 100) | 0.4 µs | 6.478 ms |
| google | 8.333 ms (120 Hz) | 300 | 300 | 8.333 ms (1.00) | 8.634 ms (**1.04**) | 0 | 141 | 158 | 0 | 0 (0.0 / 100) | 0.3 µs | 5.689 ms |
| small | 16.667 ms (60 Hz) | 300 | 300 | 16.664 ms (1.00) | 20.255 ms (**1.22**) | 0 | 164 | 135 | 0 | 0 (0.0 / 100) | 0.5 µs | 0.241 ms |
| small | 8.333 ms (120 Hz) | 300 | 300 | 8.334 ms (1.00) | 8.462 ms (**1.02**) | 0 | 149 | 150 | 0 | 0 (0.0 / 100) | 0.2 µs | 0.200 ms |

Gate from ADR 0055 D1: p95 within 1.5 display periods, and at most one swallowed
tick per 100 beats while the page animates. **All four rows pass.** The worst p95
is 1.22 periods (small page, 60 Hz).

**Run-to-run variation.** A second run on the same machine and day gave p95 of
1.08 / 1.02 / 1.12 / 1.17 periods and Google frame p50 of 5.805 and 5.372 ms.
Both runs passed the gate with no swallowed tick, so treat the p95 as "about one
period, occasionally a quarter more" and the Google frame as 5.4–6.5 ms rather
than a single number.

## What the numbers say

- **Asking is free.** `frame_due` costs 0.2–0.6 µs, so an idle tab costs under
  0.04 ms a second at 60 Hz. That is what lets the link ask on every refresh.
- **A beat lands where it is due.** The p50 is the period to within 3 µs on all
  four rows. The worst p95 is 3.6 ms over a 16.667 ms period (small page, 60 Hz),
  and no interval reached 1.5 periods in either run.
- **The Google page has little headroom at 120 Hz.** Its frame p50 is 5.4–6.5 ms
  against a period of 8.3 ms — 65–78 % of the budget for a change of one small
  box. The pacing holds here, but a heavier frame would swallow beats; the small
  page shows the same pacing for 0.20–0.47 ms a frame.
- **The two bucket columns that look alike are real.** About half the intervals
  land just under the period and half just over: when a beat comes back late, the
  next deadline is already close, so the next interval is short. That is the
  deadline loop catching up, not a gap.

## What this does not measure

- A real `CVDisplayLink` on a 60 Hz and a 120 Hz panel. Here the period comes from
  `std::thread::sleep` plus a short spin, which is steady but is not the display.
  The link's own behaviour is pinned elsewhere: `FrameClockTests.swift` (one frame
  per refresh, a dropped tick during a frame) and the `SF_SMOKE` report, which
  printed 59 ticks and 57 frames in one second on an animated page and 60 ticks
  with 0 frames on an idle one.
- Input that lands in the middle of a period. The shell skips a tick within 0.2 s
  of a scroll; that skip is not in these numbers.
- A debug build. The engine here is `--release`; a debug frame is several times
  slower and would swallow ticks at 120 Hz.
