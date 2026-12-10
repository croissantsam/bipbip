# Event loop and timer pump policy

Status: a **bounded cooperative** loop, not a real-time one. The bounds below are
implemented in `swiftforge-webapi/src/eventloop.rs` and pinned by
`swiftforge-page/tests/pump_budget.rs`; the observations in "Why" come from a
built app, not from a benchmark harness.

## Where the pump runs

| Entry point | What it does |
|---|---|
| `EventLoop::run`, `EventLoop::run_module_source` | evaluate a program or a module, then `pump` |
| `InteractivePage::render` | a frame boundary: advances the timer clock by the real time since the last frame, runs the queued `requestAnimationFrame` batch and the timers that are due (the page's and its frames'), then cascades, lays out and paints (`swiftforge-page/tests/animation_frames.rs`: the rAF callback runs at the next render, a timer it queues runs in the same frame, a self re-arming callback keeps the page ticking). `has_animations` stays true while a frame or a timer is pending, and the shell only keeps ticking such a page; without that a page that polls with rAF after its load froze |
| `EventLoop::dispatch_with`, `dispatch_event` | run DOM listeners for an event |
| `WebContext::pump_event_loop` (through `await`) | hand the interpreter one timer/rAF callback while a promise is pending |

`pump` fires timers in virtual-clock order and drains microtasks after each
callback. The virtual clock lives in `timers.rs` (a rAF frame advances it by
16 ms); it is not wall time. `performance.now()` is wall time.

## The two bounds

| Bound | Value | Scope | Knob |
|---|---|---|---|
| Timer allowance | 1 000 fires | the **document**, until a frame or a dispatch renews it | `SF_PUMP_TOTAL`, `InteractivePage::set_pump_budget` |
| Real-time slice | 100 ms | one `pump` call | `SF_PUMP_MS`, `InteractivePage::set_pump_slice` |

Rules:

- `pump` decrements the allowance once per callback it actually starts. At zero
  it returns without firing anything, so later scripts and modules find nothing
  to spend.
- The slice is checked **between** callbacks. A callback that runs longer than
  the slice is not interrupted (there is no preemption); the slice bounds how
  many callbacks one call starts, which is what keeps a single expensive
  callback from eating the document's allowance.
- `pump` never renews the allowance. Renewal happens in exactly two places:
  `InteractivePage::render` (a frame is drawn) and `EventLoop::dispatch_with` /
  `dispatch_event` (the user acted). `WebContext::renew_pump_allowance` is the
  single implementation both use.
- `pump_event_loop` spends the same allowance, and only when it has a callback
  to hand out: an `await` with nothing pending costs no fires.

## Why per-document, not per-call

The loop used to cap each `pump` call at 50 000 fires. That is not a bound: the
pump runs after every script and module, so a page whose timers re-arm
themselves — React's scheduler re-schedules `setTimeout(…, 0)` while the virtual
clock it compares against never advances — got a fresh cap for every module.

On `croissantlabs.com` (Debug build) the result was 100 % CPU, RSS growing about
14 MB/s to 1.4 GB and no frame after five minutes; `sample` put every sample
under `run_module → run_module_source → pump`. The production timing said the
same thing: `modules done` took 79.5 s with a 5 000-fire cap, and a frame
appeared in 3.35 s with a one-fire cap. With the current policy the page reaches
`render done` in ~2.2 s in Debug and Release, peaked around 220 MB of RSS, and
loaded the document once. The allowance belongs to the document so the work
cannot be multiplied by the number of scripts; it is renewed by a frame and by
an interaction so the bound covers a load, not the lifetime of a page.

## What the tests pin

| Test | Evidence |
|---|---|
| `the_timer_allowance_is_spent_per_document_not_per_module` | three modules of a self-re-arming chain each stay inside the document's allowance, `pump_fires + remaining == allowance` (every fire subtracted once, none refunded), the allowance ends exhausted, and the whole run stays under 5 s |
| `the_real_time_slice_scales_the_pump_and_bounds_it` | same page, chain and machine at a 100 ms and a 400 ms slice: neither reaches the chain's own 200 ticks, and the longer slice fires at least twice as many callbacks |
| `an_event_dispatch_renews_the_timer_allowance` | a click after exhaustion renews the allowance, runs its handler once, and lets the timers that handler scheduled fire again |

The scaling test compares two slices measured in the same run instead of
absolute durations, so a loaded machine lowers both counts and the ratio still
holds. Its anti-vacuity was checked by sabotage: a 60 s slice lets the chain
reach its own end (200 ticks) and the assertion fails.

## Limits

- No preemption: a callback that loops forever is stopped by the step budget
  (`set_step_budget`), not by the pump.
- `pump_event_loop` (the `await` path) is bounded by the count only; it has no
  slice of its own.
- Renewal is by design: a page that renders continuously gets a fresh allowance
  every frame. The budget bounds loading, and an idle page spends nothing.
- `docs/standards/js.md` still records the removed 50 000-fire cap in its timers
  row; correct it the next time that file is edited.
