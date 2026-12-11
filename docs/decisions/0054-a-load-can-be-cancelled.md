# 0054 — A load is a job the shell steps, and the shell can stop it

Status: proposed (2026-12-11). **Order steps 1 and 2 are built and run
(2026-12-11).** Step 3 is written and **not run**: its tests are in the tree but
the workspace does not compile, in crates this change does not touch
(`swiftforge-js-syntax/src/parser/class.rs` calls `get_set_modifier`, which the
tree defines nowhere, and that is true at HEAD as well; `swiftforge-webapi`
refers to `SharedDom` and `Node` without importing them). Steps 4 and 5 are not
started. The load is a stage machine
(`rust/crates/swiftforge-page/src/load/job.rs`), `NavigateOptions::stop`
carries the flag, and `navigate_with_options` is that machine with no budget,
so every existing caller, test and the Speedometer harness already run the new
path. This is the regression gate D1 asked for, and it holds: the page and FFI
suites pass unchanged.

Step 2 is built too (2026-12-11): the four calls of D1 answer, `SF_ERR_CANCELLED`
is 8, and `sf_page_load_url` is `begin` + `pump` with no budget, so an HTTP load
in this process now runs the machine. Two things the ADR did not spell out, and
that are built this way on purpose:

- **The load slot lives on `SFPage`, not on `Backend`.** The id belongs to the
  page and has to survive the backend that a commit replaces. `Backend` gains
  `begin_load`, `pump_load` and `cancel_load`; `sf_page_current_load` reads the
  slot.
- **A renderer page cannot be stepped yet.** Its document runs in another
  process, and the wire verb is D3: `sf_page_begin_load` on a remote page
  answers `SF_ERR_UNIMPLEMENTED` and says so, and `sf_page_load_url` keeps its
  blocking call for that side. Nothing pretends a step is coming.

Step 3 is written, and its verification is open: the renderer has its `Stop` arm, the browser has
`SessionState::Cancelled`, and `Backend` steps a load in a renderer process over
the wire. Three things changed with it, each because the old code broke the rule
this ADR wants:

- **Nothing is blanked when a load starts.** `Session::load_with_headers` kept
  `frame = None`, `base = None`, `damage.clear()` and `committed = None`; that is
  the "a load destroys the old frame before the new one exists" bullet in the
  Context, and a stopped load would have left a blank tab. The pixels, the
  address and the referrer policy of the document on screen now stay until the
  new document paints.
- **A frame that a stopped document already sent is dropped.** The renderer is
  told to let the document go, but its frame may be on the pipe already. The
  session drops `Frame`, `FrameShared` and `DidCommit` while stopped, so the tab
  keeps what it shows and the address stays where the visible document put it.
- **The address moves at commit.** `DidCommit` sets it, not the start of the
  load, which is what the D3 list means by a stop that keeps the address.

The remote arm differs from D2's sketch in one way, named here: `begin_load`
fetches the document and hands it over, because the browser owns the network and
the parse is in the other process, so the pump only reads the pipe. There is no
load group to cancel on this side; the wire verb and the state are what stop it.

What that buys today, and what it does not:

- **Buys:** a stop lands between stages. Set the flag and the next step answers
  `LoadStep::Cancelled`, no subresource request leaves the engine, and no page
  is produced — so the tab keeps the page it had.
- **Buys also:** four ABI calls and code 8. `sf_page_begin_load` returns at once
  with an id (never 0), `sf_page_pump_load(budget)` does one stage, and
  `sf_page_cancel_load` stops the load it names. The address bar and session
  history take the URL at commit, not at begin, so a stopped load leaves the old
  address over the old page. The shell's `SFStatus` enum carries
  `cancelled = 8`, so an unknown code never reads as an internal error.
- **Does not buy yet:** the `Stop` arm in the renderer, prefix frames, and the
  shell's stop button. A document fetch is still one blocking call, so a stop
  during the document itself waits for its bytes. `sf_page_cancel_load` runs on
  the owner thread like every other call (rule 4), so the shell must pump — not
  sit inside one call — for the stop button to be reachable.

## Context

`sf_page_load_url` is one blocking call. On the local side `load_http` calls
`Backend::for_load` → `InteractivePage` through `swiftforge_page::navigate_with_options`
(`rust/crates/swiftforge-page/src/navigation.rs`, 423 lines since step 1; the
stages live in `swiftforge-page/src/load/job.rs`), which fetches the document, walks every `<link rel=stylesheet>` in document order, parses the
whole body, loads scripts and images, lays out and paints. On the remote side
`RemotePage::load_url_with_referrer_policy` (`rust/crates/swiftforge-ffi/src/remote.rs`)
fetches through the broker, sends `Message::LoadDocument`, then
`load_with_headers` → `wait_for_frame()` blocks until the renderer answers
(`rust/crates/swiftforge-browser/src/load.rs`). Either way the engine thread is
occupied from the first byte to the last, and nothing can interrupt it.

The consequences are all in the tree and all name the same missing thing:

- **ADR 0041** exists because of it. The shell keeps five reserves (navigation,
  tab commands, selection, pointer, wheel) and drains them when the load ends.
  Its "Limits" section says the reserves "can only defer, never interrupt" and
  that deleting them "needs a cancellable load at the boundary
  (`sf_page_cancel_load`, or an engine thread per page)".
- **The wire already has the word.** `swiftforge_ipc::Message::Stop` is declared
  as "Cancel in-flight work; the frame keeps rendering its current document"
  (`rust/crates/swiftforge-ipc/src/message.rs:206`), it is listed among the verbs
  the browser may send (line 415) and pinned by a test (line 558) — and
  `RendererSession::handle` (`rust/crates/swiftforge-renderer/src/renderer/session.rs:100`)
  has no arm for it. Nobody acts on it.
- **Subresource cancellation is done.** `swiftforge_net::LoadGroup` carries an
  `AtomicBool` (`rust/crates/swiftforge-net/src/scheduler.rs`) and
  `swiftforge-net/tests/subresources.rs::a_navigation_cancels_the_pending_loads`
  proves it. Only the document load and the parse are uninterruptible.
- **The first paint is the last paint.** A page shows nothing until the whole
  document has been parsed, styled and painted, because `InteractivePage::new`
  takes the full string (`rust/crates/swiftforge-page/src/interactive.rs:276`) and
  `swiftforge_html` only offers `parse(&str)` and `tokenize(&str)`
  (`rust/crates/swiftforge-html/src/lib.rs:11`).
- **A new load destroys the old frame before the new one exists.**
  `Session::load_with_headers` sets `self.frame = None`, `self.damage.clear()`
  and `self.committed = None` before the renderer is asked for anything. A load
  that is stopped after that point would leave the tab blank.

## Decision

**A load becomes a state machine with an id, stepped by the shell on the engine
thread, cancellable between steps. The blocking call survives as a loop over
that machine, so there is one load path, not two.**

### D1 — The ABI gains four calls and one status code

```c
// Start a load and return at once. `out_load` receives the id (never 0).
SFStatus sf_page_begin_load(SFEngine*, SFPage*, const char* utf8_url,
                            const char* utf8_referrer_policy, uint64_t* out_load);

// Advance the current load by at most `budget_millis`. 0 = no budget, the shell
// chooses. Answers SF_OK while work remains and the load's final status when it
// ends.
SFStatus sf_page_pump_load(SFEngine*, SFPage*, uint32_t budget_millis);

// Stop the load `load`. An id that is not the current load is refused.
SFStatus sf_page_cancel_load(SFEngine*, SFPage*, uint64_t load);

// The load in flight, or 0. The shell paints its stop button from this.
uint64_t sf_page_current_load(SFEngine*, SFPage*);
```

`sf_page_load_url` and `sf_page_load_url_with_referrer_policy` keep their
signature and become `begin_load` followed by `pump_load(0)` until the machine
answers. Every existing caller, test and the whole Speedometer harness therefore
exercise the new path without an edit; that is the regression gate, not a
convenience.

**The status code is new.** Codes 0–7 are taken (`rust/crates/swiftforge-ffi/src/lib.rs:87`).
A cancellation is not an IO failure and must not be reported as one, so
`SF_ERR_CANCELLED = 8`. `sf_page_load_url` answers 8 when the load was stopped,
and only then. `sf_page_cancel_load` answers `SF_ERR_INVALID_ARG` for an id that
is not the current load, because that is a caller bug, not a race: a load that
finished between two calls is refused by id, and the shell ignores the answer.

### D2 — One method per operation, both sides (ADR 0046)

`Backend` (`rust/crates/swiftforge-ffi/src/backend.rs`, 459 lines) gains one
method per new operation, each a single `match` with one arm per side:

```rust
pub(crate) fn begin_load(&mut self, url: &str, policy: Option<ReferrerPolicy>) -> Result<LoadId, String>;
pub(crate) fn pump_load(&mut self, budget: Duration) -> LoadStep;   // Running | Done | Cancelled | Failed(String)
pub(crate) fn cancel_load(&mut self, id: LoadId) -> bool;
pub(crate) fn current_load(&self) -> Option<LoadId>;
```

- **Local arm:** a `LoadJob` value held by `SFPage`. `pump_load` calls
  `job.step(budget)` once.
- **Remote arm:** `RemotePage` fetches the document in `begin_load`, sends
  `LoadDocument`, and `pump_load` polls the pipe with the budget as a deadline
  instead of blocking in `wait_for_frame()`. The renderer's progress is the
  renderer's own (`Message::Frame`), so the remote arm has no parse to step.
- The two arms differ in *when* the work happens, never in *what the caller
  sees*: the same state sequence, the same status codes, the same frame rule.

### D3 — Cancellation crosses the wire as the verb that already exists

`sf_page_cancel_load` on a remote page does three things in this order:

1. `LoadGroup::cancel()` on the navigation's group, so no further subresource
   request is issued (this path is already tested, see Context).
2. `ToTarget { target, inner: Stop }` to the renderer, so a document it is
   parsing for that target is dropped. `RendererSession::handle` gains the arm;
   the wire format does not change, and `message.rs` stays as it is.
3. `SessionState::Cancelled` on the browser session, which stops `poll_idle`
   from waiting for a frame that will not come.

`Message::LoadDocument` already carries a `request_id`. The renderer keeps the id
of the document it is building and **ignores a body whose id is older than the
one it holds**, so a `Stop` that crosses a new `LoadDocument` on the wire cannot
resurrect the abandoned document. That is the only ordering rule, and it is one
comparison.

### D4 — A cancelled load leaves the committed document, and nothing else

A partial tree is discarded, never patched and never shown. Justification: the
engine would otherwise answer `sf_page_node_count`, `document.title`, the
accessibility tree and history for a document no server ever sent, and a page
that was never committed has had no script run against it, so its state is not
half-built — it is absent.

Two cases, one rule:

- **A document was committed before** (a link click, a reload, a second
  navigation): the tab keeps it, the address bar returns to its URL, and the
  frame on screen stays. This requires D5's first change: the old frame is no
  longer cleared when a load begins, only when a commit arrives.
- **Nothing was committed** (first load of a tab): the page is left with an empty
  document at the viewport it had, `sf_page_load_url` answers `SF_ERR_CANCELLED`,
  and the shell shows what it already shows for "nothing loaded". No crash page,
  no synthetic error page: a stop is an answer the user asked for.

### D5 — Progressive paint: the prefix is painted, the whole document is committed

`InteractivePage::new` stays the only way a document becomes interactive, and it
still receives the complete string. Progressive paint is a separate, cheaper
path that ends the moment the document is complete:

- The document body is fetched whole (the browser must see it whole anyway: CSP,
  content-type, the disk cache).
- After the fetch, the parse is cut at the last complete tag boundary before a
  threshold, with the thresholds **doubling**: 64 KiB, 128 KiB, 256 KiB, … So a
  2 MiB document is parsed at most 5 times, and the total parse work stays under
  `2 × N` because every prefix is at most half of the next one. The cap is
  stated, not implied.
- Each prefix is laid out and painted through the normal pipeline and pushed as a
  frame, at most **4 frames per second** and never more than **8 prefix
  frames**. A prefix frame is **paint-only**: no script runs, no resource is
  scheduled, no permission prompt is raised, and the shell keeps the load
  spinner up (it already draws the loading state transparently over the previous
  page, `macos/Shell/LoadOverlayView.swift`).
- The complete document replaces the last prefix exactly as it does today: one
  `InteractivePage::new`, one commit, one history entry.

`swiftforge_html` does not change in this step. A resumable `TreeBuilder::feed`
is the better long-term shape and is step 2 (see Consequences); the prefix
reparse is chosen first because it needs no new parser API and its cost is
bounded and provable. Where the yield happens is therefore stated exactly: **at
a threshold boundary, between a painted prefix and the next parse**, not per
token. A document smaller than 64 KiB paints nothing before commit, which is the
intended case: it commits faster than one frame.

### D6 — ADR 0041 is superseded for navigation, and kept for the rest

The shell stops deferring a navigation. A submitted address, a reload, Back,
Forward or a click on a link **starts a load**: the controller cancels the
current one and begins the new one. The other four reserves are unchanged — a
⌘T, a ⌘W, a tab click, a pointer position and a wheel step are still cheaper to
defer than to apply to a document that is about to be replaced, and ADR 0041's
drain order still governs them.

ADR 0041 is not rewritten. It gains one line under its title:

```
Superseded for the navigation reserve by ADR 0054 (2026-12-11).
```

Its "Limits" paragraph is the record of why this change exists and stays as
written.

In code, `BrowserViewController.loading: Bool` becomes `loadId: UInt64?` and
`pendingNavigation` disappears; `runPendingRequests()` keeps the rest of the
order.

### D7 — The shell owns the clock, not the engine

`SFEngineThread` (ADR 0041) already runs every FFI call on one serial thread.
The shell drives the load in slices from the main thread:

```swift
while let load = engine.currentLoad(), load == id {
    let step = engine.pumpLoad(millis: 8, load: id)   // returns at once
    if step != .running { break }
}
```

A slice is bounded at 8 ms so the stop button is answered within one slice and a
`cancel` that arrives during a fetch is seen at the next slice boundary. This
keeps thread confinement untouched: no engine thread per page, no callback from
the engine, no lock (ADR 0045 keeps its meaning).

**Known limit, stated:** a document fetch already inside `ureq` has no abort
handle — `swiftforge-net/src/scheduler.rs` says so for subresources and the same
is true of the document request. A cancel during the fetch is *ignored on
arrival, honoured on return*: the bytes are dropped, the connection is not torn
down, and the load ends at the next slice. Tearing it down needs the fetch on its
own thread, which is the same change that removes the last block on the engine
thread; it is the next ADR, not this one.

### D8 — The header and the wrapper are part of the change

`./scripts/build-engine.sh` regenerates `swiftforge_ffi.h`; the four new
functions and `SF_ERR_CANCELLED = 8` appear there, and the header is committed.
`docs/architecture/overview.md` "Status codes" gains code 8 and its sentence.
`EngineBridge.swift` gains `beginLoad`, `pumpLoad(millis:)`, `cancelLoad()`,
`currentLoad()`.

## Alternatives

- **An engine thread per page, as real browsers do.** The right end state, and
  the wrong first step: it makes every `sf_*` call concurrent, which retires
  thread confinement (ADR 0045) and every test that pins it, in one change. It is
  far cheaper *after* this ADR, because the load is then a value with a step
  function that can run anywhere.
- **Async FFI with a completion callback.** No pump loop in the shell, but the
  callback arrives on a thread the ABI does not own, and every handle would need
  a lock or a queue. That is the concurrency this ADR deliberately avoids.
- **Report a cancellation as `SF_ERR_IO`.** Zero new codes, and a lie: a stop is
  not a network failure, and the shell would show its retry overlay for it.
- **Keep the partial document on a stop.** A tree that no server sent, with no
  script run against it, would have to answer `document.title`, node counts and
  the accessibility tree. That is a fabricated page, which rule 2 forbids.
- **Stream the body into the renderer (`LoadDocumentChunk`).** The honest version
  of progressive paint for a slow server, and a wire change plus a resumable
  parser. Prefix reparse gets the visible result for a large document with no
  wire and no parser change; the chunked version is the follow-up.
- **Pump from a timer instead of a loop.** Same machine, but the loop makes the
  slice boundary explicit and testable.

## Consequences

### Tests, each naming the path

| Claim | Test |
| --- | --- |
| A stopped load answers 8 and keeps the committed document | `swiftforge-ffi/tests/load_cancel.rs::a_cancelled_load_answers_sf_err_cancelled_and_keeps_the_committed_document` |
| The previous frame is not cleared when a load begins | `swiftforge-ffi/tests/load_cancel.rs::a_load_that_is_cancelled_leaves_the_previous_frame_untouched` |
| A stale id is refused, not applied | `swiftforge-ffi/tests/load_cancel.rs::a_cancel_for_a_finished_load_is_refused_by_its_id` |
| The blocking call is a loop over the machine | `swiftforge-ffi/tests/load_pump.rs::load_url_answers_the_same_document_a_pump_loop_does` |
| A slice returns within its budget | `swiftforge-ffi/tests/load_pump.rs::a_pump_slice_returns_within_its_budget` |
| A stopped renderer abandons the document it is parsing | `swiftforge-renderer/tests/stop.rs::a_stop_abandons_the_document_being_parsed` |
| An old body cannot resurrect after a stop | `swiftforge-renderer/tests/stop.rs::a_document_with_an_older_request_id_is_ignored_after_a_stop` |
| The job steps, and a cancelled job commits nothing | `swiftforge-page/tests/load_job.rs::a_job_cancelled_before_its_last_step_commits_nothing` |
| A prefix frame paints before the last byte | `swiftforge-page/tests/progressive_load.rs::a_prefix_frame_paints_before_the_document_is_complete` |
| A prefix frame runs no script | `swiftforge-page/tests/progressive_load.rs::a_prefix_frame_paints_without_running_its_script` |
| Prefix frames are capped | `swiftforge-page/tests/progressive_load.rs::a_large_document_paints_at_most_eight_prefix_frames` |
| The stop button keeps the page and the address | `macos/SwiftForgeAppTests/LoadCancelTests.swift::testStopDuringALoadKeepsThePageAndTheAddress` |

Subresource cancellation is already proven by
`swiftforge-net/tests/subresources.rs::a_navigation_cancels_the_pending_loads`
and is not re-tested.

### Gates

1. **Cancel gate.** On the Croissant home page, `sf_page_cancel_load` followed by
   the next `pump_load` returns `SF_ERR_CANCELLED`, the pixels on screen are the
   bytes they were before the load, and the time from the cancel call to that
   return is under 50 ms. One dated run, with hardware, in
   `docs/performance/load-cancel.md`.
2. **Progressive gate.** A 2 MiB fixture produces at least two prefix frames
   before commit, and no frame's engine time (the existing `FrameStages`) passes
   8 ms on the recorded machine.
3. **No-regression gate.** `swiftforge-page`, `swiftforge-ffi`,
   `swiftforge-browser` and `swiftforge-renderer` suites pass, and
   `speedometer_full` keeps its verdicts (14 of 20 OK, the same six failures) —
   because every existing caller now runs the new path.
4. **Shell gate.** `./scripts/build-app.sh` launches, and a stop during a load
   leaves the previous page and its address visible.

### Line budgets (AGENTS.md rule 6)

| File | Now | After |
| --- | --- | --- |
| `swiftforge-page/src/navigation.rs` | 708 | **423** (the stages left) |
| `swiftforge-page/src/load/mod.rs`, `job.rs`, `prefix.rs` | — | **12 / 591** / — (`prefix.rs` not written yet) |
| `swiftforge-page/src/interactive.rs` | 493 | ~520 (`paint_prefix`) |
| `swiftforge-ffi/src/navigation.rs` | 217 | ~230 |
| `swiftforge-ffi/src/load.rs` | — | **246**, new (the four calls) |
| `swiftforge-ffi/src/backend.rs` | 459 | **617** |
| `swiftforge-ffi/tests/load_steps.rs` | — | **249**, new |
| `swiftforge-ffi/src/remote.rs` | 545 | ~610 |
| `swiftforge-browser/src/load.rs` | 220 | ~300 |
| `swiftforge-browser/src/lib.rs` | 962 | ≤ 967 — **38 lines from the limit; the stop path lives in `load.rs`, and any further growth here moves `SessionState` out first** |
| `swiftforge-renderer/src/renderer/session.rs` | 321 | ~355 |
| `macos/Shell/EngineBridge.swift` | 798 | ~835 |
| `macos/Shell/BrowserViewController.swift` | 894 | ~850 (the reserve shrinks) |

### What this does not fix

- A slow **server** still shows nothing until its bytes arrive. Steps: chunked
  delivery, then a fetch on its own thread with an abort handle.
- Parse is still whole-document for the page that is committed. A resumable
  `swiftforge_html` builder (step 2) removes the `2 × N` reparse and lets a
  prefix frame become the interactive document.
- A load still occupies the engine thread in 8 ms slices, so a page's own script
  that runs 200 ms still blocks a cancel for 200 ms.

### Order

1. **Done (2026-12-11), page side only.** `LoadJob` in
   `swiftforge-page/src/load/job.rs`, with `navigate_with_options` as that
   machine with no budget. `Backend::begin_load/pump_load` is **not** written
   yet: `Backend` lives in the FFI crate and still loads in one call. Step 2
   is where it learns to step.
   Tests, in `swiftforge-page/tests/load_cancel.rs`:

   | Test | What it pins |
   | --- | --- |
   | `a_load_whose_flag_is_already_set_fetches_nothing` | a stop before the first step sends no request |
   | `a_stop_lands_between_the_document_and_its_stylesheets` | a stop during the document leaves the stylesheets unrequested |
   | `the_stages_of_a_whole_load_each_take_one_step` | document, three sheets and the render are separate steps: 4 requests, the page still paints |
   | `a_flag_nobody_set_lets_the_load_end_in_one_call` | a zero budget is the blocking call |
   | `a_failure_carries_the_message_the_blocking_call_returned` | a failed document keeps its message |
   | `cancelling_the_group_is_not_cancelling_the_load` | the group stops subresources; only the flag stops the load |

   The stage order is the order of the function this replaced, and the page
   the machine returns is the page that function returned: the existing page
   suite is what proves it.
2. **Done (2026-12-11).** `sf_page_begin_load` / `pump_load` / `cancel_load` /
   `current_load`, `SF_ERR_CANCELLED = 8`, header regenerated. `Backend` gains
   `begin_load/pump_load/cancel_load`; the id and the slot live on `SFPage`,
   because the id is the page's, not a backend's.
3. **Written (2026-12-11), not yet run.** `Stop` in the renderer
   (`swiftforge-renderer/src/renderer/session.rs`), `SessionState::Cancelled`
   and `Session::stop` (`swiftforge-browser/src/{lib,load}.rs`), the remote arm
   of `Backend::begin_load/pump_load/cancel_load`
   (`swiftforge-ffi/src/{backend,remote}.rs`), and the frame clearing moved to
   commit. Tests:

   | Test | What it pins |
   | --- | --- |
   | `swiftforge-renderer/tests/process.rs::a_stop_keeps_the_pixels_and_the_address_the_tab_had` | a stopped document never commits; pixels and address are the ones on screen |
   | `process.rs::a_load_after_a_stop_still_paints` | a stop is not a broken session |
   | `swiftforge-renderer/tests/remote_steps.rs::a_remote_load_is_stepped_and_a_stop_keeps_the_tab` | the same over the C ABI, a real renderer process and a loopback socket |
   | `remote_steps.rs::a_remote_load_commits_when_its_frame_arrives` | a stepped remote load that finishes commits, with pixels and address |

   These four have not been executed. A `/tmp` copy with a local stand-in for
   the missing `get_set_modifier` got as far as `swiftforge-webapi`, which was
   also mid-refactor, so nothing was run against the real tree. Record the run
   before this step is called built.
4. Prefix frames.
5. The shell: a stop button, `loadId`, and the navigation reserve deleted from
   `BrowserViewController`, with the "Superseded by" line added to ADR 0041.
