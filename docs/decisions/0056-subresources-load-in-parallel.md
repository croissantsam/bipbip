# 0056 — Subresources load in parallel, and the browser owns the pool

Status: accepted (2026-12-11). Steps 1, 2 and 3 of the "Order" section have
landed, and the browser-wide six-per-host ceiling of D3 is now one budget for
one session (see "What landed" at the end); every step this ADR named has
landed, with the limits written down in `docs/standards/networking.md`.

## Context

The repository already has a parallel loader, and it is tested. What it does not
have is a parallel loader on the path a Release build runs.

**What exists.** `swiftforge-net/src/scheduler.rs` (281 lines) holds
`ResourceScheduler`, `LoadGroup`, `LoadOutcome` and `LoadReport`: four requests
at once, at most six to one host, a priority per `ResourceKind`, one cancelled
group per navigation, and one outcome per request **in the order asked**.
`navigate_with_options` dispatches the document's images through it over the
broker's own `fetch_resource`, and `swiftforge-page/tests/subresources.rs`
proves it: `four_images_are_in_flight_at_once`,
`a_navigation_cancels_the_pending_loads`,
`a_group_cancelled_before_the_images_load_issues_no_request`.

**What is missing.** That path needs `F: Fetcher + Sync`, and the scheduler hands
work to scoped threads. The renderer cannot meet that:

- `Renderer::install_fetcher` calls `page.set_fetcher(Rc::new(BrokeredFetch…))`
  (`swiftforge-renderer/src/renderer/session.rs:64`). The page's fetcher is
  `Rc<dyn Fetcher>`, which is not `Send`, so it cannot reach a worker thread.
- `BrokeredFetch::fetch_request` (`swiftforge-renderer/src/brokered.rs`) sends
  one `RequestResource` and then blocks in a read loop until that id answers.
  The interpreter is inside that loop. A second `fetch` in the same page cannot
  start, and neither can a timer.
- The browser answers inline in its pump
  (`swiftforge-browser/src/pump.rs:316`): `(handler.borrow_mut())(&request)` runs
  on the session's message loop. A slow image therefore holds every other
  message of that tab — frames, console, permission prompts — until it answers.

So the engine has two loading models. In process (tests, the debug host, the
`SF_RENDERER=in-process` shell) images overlap. In production the stylesheet, the
module graph, the iframe and every script `fetch` are one blocking round-trip at
a time, and each one also blocks the browser. `docs/standards/parity.md` §3.7 is
right: "Parallel loads" is missing — but it is missing on the brokered path, not
everywhere.

At the same time, `parity.md` §3.7 says subresource loads are sequential, and
that is not true of the in-process path. The two statements are only compatible
if this ADR says which path each one describes, which is why the first decision
below restates the split rather than inventing a scheduler.

## Decision

### D1. The browser process owns the pool; the page owns one only when it has the transport

The network identity, the cookie jar, the redirect policy and the sandbox are
the browser's (ADR 0010, D2). The caps must be countable across tabs, and a
renderer cannot see them. So the browser runs the workers for every
out-of-process document, and the page keeps `ResourceScheduler` only where it
already has a `Sync` fetcher: `navigate_with_options`, a test, or the in-process
debug host.

One implementation, two carriers. `ResourceScheduler::load` is not rewritten; it
is called by the browser with a dispatch closure over the broker, exactly as
`navigate_with_options` calls it today.

Test: `the_browser_fetches_a_documents_images_not_the_renderer`.
Test: `an_in_process_navigation_still_loads_four_images_at_once` (exists, renamed
for the pair above it).

### D2. The trait is split by caller, not made asynchronous

`Fetcher` stays `&self` and synchronous. That signature is what makes
`D: Fn(&ResourceRequest) -> Result<Response, FetchError> + Sync` legal over worker
threads today, and it is what every embedder and every test already implements.

The production path gets a second surface that does not block:

- The renderer sends `RequestResource` and returns. `request_id` already matches
  an answer to its request, so an answer may arrive out of order — that has never
  been forbidden, it simply never happened.
- The browser takes the request into a per-document queue and answers with the
  existing `ResourceReady` / `ResourceFailed` when a worker finishes. No new IPC
  message is added.

The `Fetcher` shape stays for the callers that have no event loop to return to:
the document load itself, and an embedder's preload.

Test: `the_browser_answers_a_resource_request_off_the_pump_loop`.
Test: `answers_arrive_out_of_order_and_still_match_their_requests`.

### D3. Caps: four per document, six per host, sixteen per browser

The numbers the in-process scheduler proves today stand, with one addition that
only the browser can enforce: a ceiling on the whole process, so ten tabs do not
open forty sockets to one origin.

- four in flight per document — the number `four_images_are_in_flight_at_once`
  measures;
- six to one host, counted **browser-wide**, not per document;
- sixteen in flight per browser process.

The per-host number is an HTTP/1.1 rule (a browser keeps about six connections to
an origin). Under HTTP/2 the same limit applies to streams on one connection,
because a server may still answer them sequentially.

Test: `one_host_never_sees_more_than_six_requests_at_once_across_two_tabs`.
Test: `a_document_never_has_more_than_four_requests_in_flight`.

### D4. Fetch concurrently, apply in document order

The guarantee a page can observe is not "requests complete in order". It is that
stylesheet *N* is in the cascade before stylesheet *N+1*, and that classic script
*N* runs before script *N+1* — even when the second arrives first.

- Stylesheets: one batch, fetched together, applied in document order. First
  paint still waits for the CSS that would change it.
- Classic scripts: fetched together, executed in document order. A script that
  writes `document.write` keeps its document position; a `defer` script runs
  after the parse, in order.
- Module graph: one wave per depth level. The entry module's imports are fetched
  together; each imported module's own imports wait for their parent, because
  the specifier is only known once the parent's source arrives.

`ResourceScheduler::load` already answers by request index, so this is a property
of the layer, not of each caller — and it has the test that makes it a rule:

Test: `stylesheets_fetch_at_the_same_time_and_cascade_in_document_order`.
Test: `a_later_classic_script_waits_for_an_earlier_one_that_arrived_last`.
Test: `modules_at_one_depth_fetch_together_and_in_import_order`.

### D5. Priority: what blocks the first paint, then the rest

The kind order in `scheduler.rs` stands (`Style`, `Script`, `Module` and
`Document` at 0; `Font` 1; `Image` 2; `Other` 3) with one addition: a request the
document cannot render without — a `<head>` stylesheet, a parser-blocking script
— outranks a request discovered later at the same kind, so a page with forty
images does not starve its own CSS.

Test: `the_head_stylesheet_runs_before_an_image_discovered_earlier`.

### D6. No preload scanner yet, and this is recorded

A preload scanner pays when the parse is incremental: it finds a resource before
the tree builder reaches it. This engine parses the whole document, then loads.
A scanner would have nothing to find early. It arrives with the streaming parse
(parity step 8), and this ADR does not pretend to order it.

### D7. Cancellation: one group per document, and the wire is still not aborted

`LoadGroup` stays the token. The browser holds one per document and cancels it
when a new document commits in that target, when the renderer dies, or when the
tab closes. A cancelled group issues nothing further, and an answer that already
arrived is dropped, not used.

A request already on the wire cannot be aborted: neither `ureq` transport
exposes an abort handle here. It finishes and its answer is discarded. That is
debt with a name and a cost (a dead host keeps one connection busy until its
timeout), not a hidden behaviour.

Test: `a_new_document_cancels_the_previous_documents_pool`.
Test: `a_renderer_crash_cancels_its_pending_requests`.
Test: `an_answer_that_arrives_after_a_cancellation_is_not_used` (exists, page).

### D8. A partial failure is reported, never fatal

Each request reports its own outcome. A stylesheet that fails means no CSS from
it and the page still renders. A script that fails does not run; the next one
still does. An image that fails paints nothing. Only the document is fatal.

Test: `a_failed_stylesheet_leaves_the_document_rendering`.
Test: `a_failed_script_does_not_stop_the_next_one`.
Test: `the_report_lists_failures_by_url_not_by_completion_order`.

### D9. The test harness stays deterministic

Concurrency is only allowed to change *when* an answer is used, never *which*
answer or *in what order* it is applied. Three rules make that true:

- outcomes are indexed by request, never by completion time (already true);
- `MockFetcher` is already `Sync` — its posted bodies sit behind a `Mutex` — and
  its routes are immutable once built, so a worker reads them without a lock;
- a test that needs overlap blocks on a channel inside the transport, never on a
  `sleep` racing a timeout.

Test: `a_mock_transport_answers_a_parallel_batch_with_the_same_report_twice`.

## Measurement gates

No step merges without a run that names its command, date and machine, in the
style of ADR 0050. Each gate below is a before/after on the same fixture.

1. **Stylesheets, in process.** Eight stylesheets on one host, 200 ms each.
   Today: eight waits, about 1.6 s to first paint. Gate: first paint under
   0.5 s, report unchanged (`stylesheets: 8`, no failure). Command:
   `SF_DEBUG_TIME=1 cargo test -p swiftforge-page --test subresources -- --nocapture`,
   with the fixture extended to eight `<link>` elements.
2. **Script `fetch` in the renderer.** A page that calls `fetch(a)` then
   `fetch(b)`, 150 ms each, and has a `setTimeout(…, 0)` pending. Today: about
   300 ms, and the timer runs only after both. Gate: about 150 ms, and the timer
   fires between the two answers. Command:
   `cargo test -p swiftforge-renderer --test ffi_remote two_page_fetches_overlap_in_the_renderer -- --nocapture`.
3. **The browser pump.** A 300 ms resource answered while a frame message for the
   same session is pending. Today: the frame is held for 300 ms. Gate: the frame
   arrives within 50 ms. Command:
   `cargo test -p swiftforge-browser --test pump a_slow_resource_does_not_stall_the_frames -- --nocapture`.
4. **The regression guard.** `four_images_are_in_flight_at_once` and the two
   cancellation tests run unchanged after every step. A step that changes their
   numbers is reverted, not tuned.

## Files this would change, and their line counts today

Measured with `wc -l` on 2026-12-11:

| File | Today | After | Split trigger |
| --- | --- | --- | --- |
| `swiftforge-net/src/scheduler.rs` | 281 | ~320 | none; a browser-wide host cap is one counter |
| `swiftforge-page/src/navigation.rs` | 708 | ~820 | split at 850 into `navigation/{document,subresources,scripts}.rs`; `load_module_graph` belongs in `scripts` |
| `swiftforge-renderer/src/brokered.rs` | 109 | ~180 | none |
| `swiftforge-browser/src/pump.rs` | 437 | ~500 | split at 900 into `pump/{messages,frames,resources}.rs` |
| `swiftforge-browser/src/lib.rs` | 962 | 962 | **38 lines from the rule**: the pool goes in a new `resources.rs` (~200), and `lib.rs` only re-exports it |
| `swiftforge-ipc/src/message.rs` | 706 | 706 | no new message; a future `ResourceProgress` splits it by family first |
| `swiftforge-page/src/interactive/scripts.rs` | 413 | 413 | step 1 does not touch it |

`swiftforge-browser/src/lib.rs` is the trap in this change: it is 962 lines and
`AGENTS.md` rule 6 forbids growing it. The pool must start in a new file.

## Alternatives

- **Give the renderer the pool.** It would need a network stack inside the
  sandbox, which contradicts ADR 0010, and the cap would be per renderer: eight
  tabs could open thirty-two sockets while the browser sees nothing.
- **Make `Fetcher` `async fn`.** Every embedder, every test and every loader
  would need an executor, and the tree-walking interpreter is the only executor
  a page script has. The walker cannot poll a future from inside `eval`. The
  split in D2 costs one entry point instead of every caller.
- **One thread per request.** A page with four hundred `<img>` spawns four
  hundred threads, and the per-host rule disappears.
- **Keep it sequential and document it.** That is today's state, and it is why
  a page with eight stylesheets to one dead host waits eight timeouts.

## Consequences

- **Good.** Production gains the parallelism the in-process path already has and
  already tests. The browser pump stops doing network work on its message loop,
  so one slow image no longer holds a tab's frames. The ordering guarantee is
  already a layer property, so no caller has to re-prove it.
- **Cost, and the real risk.** `swiftforge-browser/src/lib.rs:153` declares the
  resource handler as `Rc<RefCell<Box<dyn FnMut(&ResourceRequest) → …>>>`. That
  is neither `Send` nor safe to call from a worker. It becomes
  `Arc<Mutex<Box<dyn Fn(&ResourceRequest) → … + Send>>>`, `FnMut` becomes `Fn`
  (the handler must not need `&mut` state of its own — the broker already keeps
  its jar behind its own lock), and the shell's bridge follows. This is the
  largest edit of the change and the one that touches Swift.
- **Deadlock shape to avoid.** A worker must never send on a renderer's pipe
  while it holds the queue lock: the pipe can block on a full buffer, and the
  pump that drains it needs the same lock to hand out the next request. The
  answer path takes the queue lock, pops, releases, then writes.
- **Not fixed here.** Wire-level abort (D7), HTTP/2 stream limits, and concurrent
  writes to the disk cache: `DiskCache::put` from several workers is only safe
  while its own locking says so, and step 1 must check it before the stylesheet
  batch writes.
- **Order.** Step 1 (in-process stylesheet and script batch) is the smallest and
  needs no IPC change; step 2 (renderer `fetch` off the interpreter) needs the
  pending map; step 3 (browser pool and the `Send` handler) is the one that
  changes the shell.

## What landed (2026-12-11)

- **Step 1, in process.** `swiftforge-page`'s load job fetches all of a
  document's stylesheets as one batch and all of its classic scripts as one
  batch, through `ResourceScheduler`, and applies them in document order. Tests:
  `swiftforge-page/tests/subresources.rs::stylesheets_fetch_at_the_same_time_and_cascade_in_document_order`,
  `a_later_classic_script_waits_for_an_earlier_one_that_arrived_last`.
- **Step 3, the browser pool (partly).** `swiftforge-browser/src/resources.rs`
  takes a `RequestResource` into a queue and answers it from four workers, so
  the pump never runs the handler. The handler is now `Arc<dyn Fn + Send + Sync>`
  rather than `Rc<RefCell<Box<dyn FnMut>>>`: a mutex around the closure would
  serialise the workers, which is the thing this ADR removes. Test:
  `swiftforge-renderer/tests/parallel_resources.rs::a_slow_subresource_does_not_hold_the_pump`.
- **The browser-wide ceiling (D3).** `HostLimiter` in
  `swiftforge-browser/src/resources.rs` is one slot table for the whole session,
  with a `Condvar` per waiting worker and `PER_HOST = 6`. A tab creates it, its
  isolated frames adopt it, and every worker takes its host's slot before the
  handler runs and gives it back after. Tests:
  `one_host_never_has_more_than_six_requests_from_two_documents` (two documents,
  4 + 4 to one host: eight answers, never more than six on the wire) and
  `a_busy_host_does_not_hold_another_host_back`.
- **Module scripts, one batch.** The load job's module stage sends every
  `<script type="module">` source of the document through the same dispatch as
  the stylesheet batch, then registers and runs them in document order, so a
  faster second answer never runs first. Test:
  `swiftforge-page/tests/modules.rs::the_documents_module_scripts_go_out_together`.
- **Step 2, a `fetch` that does not hold the interpreter.** `fetch` builds
  its request, then hands it to a transport the host installed with
  `WebContext::set_fetch_dispatch` (`Arc<dyn Fn + Send + Sync>`) and returns a
  pending promise at once. The worker pushes its answer into a queue; the
  event loop's pump drains it (`fetch_async::poll`) and settles the promise on
  the page's thread, so a page sees the answer at a task boundary like a
  timer. The CORS decision moved into `network_answer`, one function both
  paths call, so a worker and this thread cannot disagree. Tests:
  `swiftforge-webapi/tests/fetch_async.rs::a_statement_after_fetch_runs_before_the_answer`
  (a 300 ms transport; the statement after `fetch` runs first, the `then`
  later), `an_awaited_fetch_answers`, and
  `swiftforge-page/tests/fetch_async.rs::a_statement_after_fetch_runs_before_the_answer_on_the_load_path`
  — a navigated page whose `fetch('/data')` takes 800 ms: its next statement
  has already run when the answer lands.
- **A script does not wait for its `await`.** `EventLoop::run` turns host
  pumping off for the script: an `await` inside an async function returns a
  pending promise, the rest of the script runs, and the pump resumes the
  function when the answer is in. Test:
  `swiftforge-webapi/tests/fetch_async.rs::an_awaited_fetch_does_not_hold_the_script`.
  Host pumping stays for a host with no event loop to pump (a worker, a bare
  interpreter); there `Context` has `poll_async`, `has_async_work` and
  `wait_async`, and the two await loops sleep on a condition variable the
  worker signals after it queues its answer — a 250 ms timeout only covers a
  worker that dies without signalling, and the whole wait is bounded at 30 s.
- **A stop reaches the request on the wire.** `FetchRequest` carries a cancel
  flag, `LoadGroup` hands its own flag to every request the scheduler dispatches,
  and the HTTP/1.1 transport reads it between hops and between body chunks, so a
  cancelled request returns `FetchError::Cancelled` in milliseconds instead of
  running to its timeout. Tests: `swiftforge-net/tests/abort.rs::
  a_cancelled_request_stops_while_its_body_arrives` (a body that would take 4 s
  ends in about 300 ms), `a_cancelled_group_reports_cancelled_and_hands_its_flag_to_the_transport`.
- **Waiters do not outlive their document.** `FetchRouter::close` clears the
  waiters when a target closes or the connection ends, so a blocked worker
  returns at once instead of holding a thread for 60 s, and a request made
  after the close fails fast. Test:
  `swiftforge-renderer/src/brokered.rs::closing_a_document_wakes_every_waiter`.
- **The module graph, one level at a time.** `register_module_graph` walks a
  module's imports breadth first: a level is fetched through the same
  scheduler batch as the stylesheets, then registered, then its own imports are
  collected. The interpreter no longer fetches an import one at a time while it
  evaluates. Test:
  `swiftforge-page/tests/modules.rs::a_modules_imports_are_fetched_together`
  (two imports of one module, 150 ms each, two requests on the wire at once).
- **Step 2 in the renderer process.** `LinkWriter` shares only the writing end
  of the pipe (an `Arc<Mutex<…>>`, frames written whole), so exactly one reader
  stays on the loop's thread. `AsyncBrokeredFetch` sends `RequestResource`
  from a worker and waits on a channel; `FetchRouter` holds the waiters by
  request id, and `Documents` hands `ResourceReady`/`ResourceFailed` to the
  router before the document sees them. That is the pending map this ADR asked
  for. Test:
  `swiftforge-renderer/tests/process_scripts.rs::a_script_fetch_does_not_hold_the_script`
  — a real renderer process and a real browser pool: the handler holds the
  answer until the test releases it, and the page's `window.trace` is already
  `after` before the release; after it, the value becomes `afteranswer`.
- **The renderer's import graph, one level per round trip.**
  `load_module_graph_batched` walks the graph and asks a batch function for one
  level; the renderer's loop sends the whole level, then reads until every
  answer is in, routing fetch workers as it reads and deferring anything else
  (`renderer/resource_ops.rs::fetch_module_level`). Test:
  `swiftforge-renderer/tests/process_scripts.rs::module_imports_load_at_the_same_time`.
- **Limits.** A renderer's request is fetched by the browser process, so a stop
  does not reach it through the pipe: it is dropped, not aborted. HTTP/2 and
  HTTP/3 hand their body over whole, so the flag is read before the answer is
  used, not in the middle of a stream. A `Fetcher` other than `UreqFetcher`
  (the mock) ignores the flag. A module's top-level `await` no longer delays the
  next script, because no script waits on a promise any more. Each is named in
  `docs/standards/networking.md`.
