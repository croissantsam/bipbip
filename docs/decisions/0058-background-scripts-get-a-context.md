# 0058 — Background scripts get a context of their own

Status: accepted (2026-12-11). D5 landed the same day: the registry is
`swiftforge_origin::ServiceWorkerStore` (`Arc` + `Mutex`, one store per
browser), a page reaches it through `swiftforge_webapi::service_worker::ServiceWorkerHost`,
`swiftforge_browser::Session::set_service_worker_store` owns it, and the
renderer asks over the pipe. The verbs are `RegisterWorker`, `GetRegistration`,
`ControllerFor`, `ActivateWorker` and `UnregisterWorker`, answered by
`WorkerRegistered { registration }`, `WorkerRefused { kind, message }` and
`WorkerRemoved { removed }` — two more requests than the three below, because
the controller check needs the document URL and the activation is a real state
change in the browser. Tests:
`swiftforge-webapi/tests/service_worker.rs::a_registration_made_in_one_tab_controls_a_later_document`
and, across two real renderer processes,
`swiftforge-renderer/tests/service_worker_tabs.rs::a_registration_made_in_one_tab_controls_a_later_document`.

Two rules landed with it, because D5 is worthless without them. **A host that
cannot answer is not an empty registry**: `ServiceWorkerHost` returns a
`Result` for every read, `getRegistration()` rejects instead of answering
`undefined`, `controller` stays `null` but writes the failure to the console,
and a registration that the browser could not activate stays installing
(`swiftforge-webapi/tests/service_worker.rs::a_browser_that_cannot_answer_is_not_an_empty_registry`,
`swiftforge-renderer/src/service_worker.rs::tests::a_dead_pipe_is_not_an_empty_registry`).
**The in-process backend asks the same store**: the engine's `ServiceWorkerStore`
is installed on a `Backend::Local` page too, so the debug/test escape does not
refuse what a renderer page is allowed to do
(`swiftforge-ffi/src/backend.rs::tests::an_in_process_page_registers_into_the_engines_store`).
**D6, broker half (2026-12-11).** `swiftforge-browser/src/service_workers.rs`
holds the registry verbs and the interception point: `ServiceWorkers::intercept`
returns the controller's answer for a request inside an activated scope, and
`None` sends the request to the network. The worker itself is a seam,
`FetchInterceptor`, which the D2 worker host implements over the pipe; a browser
with none installed never intercepts, so a registration that cannot answer
changes nothing. Tests:
`swiftforge-renderer/tests/service_worker_fetch.rs::a_controlled_request_is_answered_by_its_worker`
(the network handler is never asked for the controlled URL) and
`a_request_outside_the_scope_reaches_the_network`.

**D6, deadline (2026-12-11).** A worker that does not answer loses the request
at 5 000 ms (`service_workers::FETCH_DEADLINE`): the browser sends it to the
network and writes a console line naming the worker's URL. The browser never
waits for a worker: `FetchInterceptor::start_fetch_event` returns a
`Receiver<FetchAnswer>` at once, the request is parked, and every wait loop
(`pump` and `query`) drains the parked requests with one `try_recv` each. A host
that dropped its sender is a dead worker, so the request goes back at once
instead of at the deadline. Tests:
`swiftforge-browser/src/service_workers.rs::tests::a_worker_that_misses_its_deadline_is_a_fallback`,
`a_dead_worker_gives_the_request_back_at_once`,
`swiftforge-renderer/tests/service_worker_fetch.rs::a_worker_that_never_answers_gives_the_request_back_to_the_network`,
`the_browser_does_not_wait_for_a_worker_that_never_answers` (the slowest pump
stays under 400 ms while the worker is silent for a third of a second, and the
request is still the worker's). The `FetchEvent` verbs still land with the host,
because a message needs a process to carry it. `swiftforge-browser/src/lib.rs` gave 207 lines to `host.rs` (the
renderer process) and its service worker state to `service_workers.rs` on the
same day.

D1 to D4 and the rest of D6 to D7 stay as written and are not started, except
for the page-side half of D1/D2/D6 below.

**D1/D2/D6, page side (2026-12-11).** The worker global scope exists and its
script runs (`swiftforge-webapi/src/service_worker/runtime.rs`): when a
registration activates, the page starts a realm on a thread of its own, which
fetches the script with the document's own policy (`worker_fetch.rs`), runs it
with `self`, `addEventListener`, `skipWaiting`, `clients`, `fetch`, `caches`,
`console` and `location` — and no `document` or `window` — dispatches `install`
and `activate`, and answers one `fetch` event at a time
(`service_worker/event.rs`). A page `fetch()` inside the scope is offered to the
worker before the network; `respondWith` answers it, and an unanswered event
leaves the request to the network. Tests:
`swiftforge-webapi/tests/service_worker_script.rs::a_worker_script_runs_and_answers_the_fetch_with_respond_with`,
`a_cached_response_answers_the_fetch_with_the_network_off`,
`a_worker_that_does_not_answer_leaves_the_request_to_the_network`.
**The worker outlives its document (2026-12-11).** The registration is recorded
per origin in the process (`runtime::note_registration`), and the realm starts
on the first request it must answer — or at activation when the page has a
fetcher, so `install` can cache what a reload needs. A later document of the same
origin finds the same worker: `swiftforge-webapi/tests/service_worker_script.rs::a_worker_outlives_the_document_that_registered_it`,
and in a real renderer process
`swiftforge-renderer/tests/service_worker_script.rs::a_renderer_page_registers_a_worker_and_its_fetch_is_answered_with_the_network_off`
(reload, the browser's network refusing every URL, the worker's answer reaching
the page). **A navigation can ask the worker for its own document**:
`QueryKind::ServiceWorkerDocument` / `QueryValue::Document`,
`Session::service_worker_document`, and the renderer answers it from the worker
already running in that process (`runtime::document_for`). The shell's load path
asks it before the network: `RemotePage::load_url` and `begin_load` check the
browser's registry (`store.controller_for`) and then ask
`Session::service_worker_document`, so a reload is served with no network at all
(`swiftforge-renderer/tests/service_worker_reload.rs::a_reload_is_answered_by_the_worker_with_the_network_off`,
the loopback server stopped before the reload).

**The broker decides for every request it sees (2026-12-11).** D6's seam was
wired to the renderer: `ServiceWorkers::begin_fetch` asks the process that runs
the realm with `ServiceWorkerFetch`, and the renderer answers from that realm
(`ServiceWorkerFetchAnswer`). A subresource the load pipeline requests is
therefore offered to its worker before the network, and only a worker that
declines, stalls or dies lets the request through; a worker's own script is
fetched by the browser and never offered to the worker (`service-workers mode:
none`). The page's own `fetch()` keeps its in-process interception, which is
the one path the broker never sees. Test:
`swiftforge-renderer/tests/service_worker_subresource.rs::a_subresource_is_answered_by_the_worker_with_the_network_off`.

**Cache Storage is the browser's, and scripts can be imported (2026-12-11).**
One `StorageManager` in the browser
(`swiftforge_browser::cache_storage::CacheStore`) serves the page and the worker
that answers for it, wherever they run: a renderer page asks over its pipe
(`Message::CacheRequest`/`CacheAnswer`), and a worker host asks over the host
protocol (`HostEvent::Cache`/`HostCommand::CacheAnswer`), which the host forwards
while the realm waits. The store used to be a process-global, which only held
while the worker ran in the page's process. Tests:
`swiftforge-webapi/tests/service_worker_script.rs::the_page_and_the_worker_share_one_cache`
(one process) and
`swiftforge-ffi/tests/service_worker_cache.rs::the_page_and_the_host_worker_share_one_cache`
(the page writes, the worker in its host process reads that entry, and the page
reads the entry the worker wrote).
`importScripts` loads a helper into the worker's own realm under the document's
policy (`…::an_imported_script_runs_in_the_worker_scope`).

**The two realms talk (2026-12-11).** `controller.postMessage(data)` reaches the
worker as a `message` event, and `clients.matchAll()[0].postMessage(data)`
reaches the page at its next task; the value crosses as a structured clone
(`swiftforge-webapi/tests/service_worker_script.rs::the_page_and_the_worker_swap_messages`).
The worker sees the document that controls it as one client, named by its URL.

**The worker has a host process of its own (2026-12-11).** D2 is built:
`swiftforge-worker-host` is a process that owns one realm, and the browser owns
the process, one per origin (`swiftforge_browser::worker_host::WorkerHosts`).
The browser fetches the worker's script for it, sends it with `Init`, and offers
every controlled request before the network; the answer comes back as one frame.
A host outlives every tab, so a worker answers a later tab with the network off
(`swiftforge-renderer/tests/service_worker_host.rs::the_worker_answers_after_the_tab_that_used_it_is_gone`,
which closes the first tab, stops the server, and still gets the script from the
worker in a second tab). A host that cannot start leaves the request to the
network.

The shell uses it (2026-12-11): the engine owns one registry
(`SFEngine.worker_hosts`, chosen by `locate_worker_host`) and gives it to every
tab at `sf_page_create`, so every tab of the browser shares the same host
processes and a navigation is offered to the host before the network
(`swiftforge-ffi/tests/service_worker_host.rs::a_worker_answers_a_later_tab_after_the_tab_that_used_it_closed`,
which registers in one tab, closes it, stops the server, and still gets the
document and its script in a second tab). The app bundle ships and signs the
host beside the renderer (`scripts/build-app.sh`).

The renderer is told (`Message::ServiceWorkerHosted`) once the browser serves it
from hosts, and starts no realm of its own: the registration's script is loaded
once, for the host (`swiftforge-ffi/tests/service_worker_host.rs` asserts one
request for it). Without a host binary, nothing is sent and the renderer keeps
its realm.

What this does not do: a host starts on the first controlled request, so the
browser must fetch its script while the network is up (an origin whose first
controlled load is offline has none); the host has no sandbox profile of its own yet, and its
`fetch`/`importScripts` use the engine transport rather than the browser's pipe,
so they carry no cookies; `postMessage` between the page and a host is the
in-process queue until the protocol grows that verb; the page's own `fetch()` is
still decided in the page's process rather than by the broker; and push and
Background Sync are absent.

## Context

`navigator.serviceWorker` registers a worker, and nothing else happens. The
registry (`swiftforge-origin/src/service_worker.rs`, 242 lines) holds the
script URL, the scope and the state machine; `register()` advances Installing →
Activated as the next task, exactly as a browser does when its install has
nothing to do. There is no worker global scope, so no script is fetched, no
`install` runs, and no `respondWith` can answer a fetch.
`swiftforge-webapi/src/service_worker.rs` says this in its own module doc, and
`postMessage` is absent rather than a no-op.

Two facts make the gap structural, not a missing method:

1. **The registry lives on the wrong side.** Its doc says "the browser process
   decides whether a request is inside a scope, because the renderer has no
   network and must never be the one that says this response is served
   offline". The code does the opposite: `REGISTRY` is a `thread_local` in
   `swiftforge-webapi`, so it lives in whichever process holds the page. A tab
   that closes loses every registration it made, and `swiftforge-browser`
   (`pump.rs`, the `RequestResource` arm) has nothing to consult.
2. **There is nowhere to run a script that has no document.** `InteractivePage`
   owns one `Interpreter` over a `WebContext` over `WebState`, and that context
   answers DOM questions by design. A worker has no DOM, no `window`, no
   document URL, and — for a service worker — no document lifetime at all.

What a background script needs is small and known: a context, a message
channel, a lifetime, and a fetch path. This ADR decides all four, plus where the
code lives under AGENTS.md rule 7.

## Decision

**Background scripts get their own family, `swiftforge-workers`, and a worker
runs where its lifetime can be honest: a dedicated worker as a thread of the
page's renderer, a service worker as a process the browser owns.**

### D1. A worker is an `Interpreter` with a `WorkerContext`, not a page

A worker is a second `Interpreter` built with a `WorkerContext`, a
`swiftforge_js::Context` implementation that answers the handful of globals a
worker has and nothing else. `get_prop`/`set_prop`/`call_method` answer `None`
for everything that is not a worker global, so a DOM-shaped object cannot be
reached even by name: `document`, `window`, `localStorage`, `parent` and
`top` are absent, and reading them is a plain `ReferenceError`, not a refusal
that says the engine knows what they are.

The precedent is already in the tree: `swiftforge-webapi/src/context/frames.rs`
builds a child `Interpreter::new(&ctx)` over its own globals and installs them
one by one. A worker does the same with a narrower context and no DOM at all.

The worker global scope (`global.rs`) holds: `self` and `globalThis` (the same
object), `postMessage`, `onmessage` plus `addEventListener('message')`,
`removeEventListener`, `close`, `setTimeout`/`clearTimeout`/`setInterval`/
`clearInterval` and `queueMicrotask` over the worker's own timer queue (not the
page's), `console`, `location` (the script's URL), `navigator` with `userAgent`
and `language` only, `performance.now`, `crypto.randomUUID`, `atob`/`btoa`,
`fetch` over the crate's `Host`, and `importScripts` for a classic worker.

Module workers (`new Worker(url, {type: 'module'})`) run the same way through
`EventLoop::run_module_source`, which already exists for documents; they are
part of this decision because the entry point costs one branch, not a second
mechanism. `importScripts` is refused in a module worker, as the spec says.

Test: `a_worker_runs_its_script_and_its_globals_are_the_worker_ones`,
`a_worker_has_no_document_and_no_window`.

### D2. A dedicated worker is a thread inside the page's renderer; a service worker is a process

The two lifetimes differ, so the two mechanisms differ. This is not two designs
for one feature; it is the same `Interpreter` and the same channel under two
owners.

| | Dedicated worker (`new Worker`) | Service worker |
| --- | --- | --- |
| Lives in | the page's renderer, one thread per worker | its own worker-host process, one per origin |
| Lifetime | the `Worker` object: `terminate()`, the document's navigation, the renderer's death | independent of any document: idle timeout, browser quit |
| Network | through the renderer's brokered `Link` | through its own `Link` to the browser broker |
| Why | a page's helper is dead when the page is dead | a registration that dies with its tab is what a service worker exists to prevent |

A thread is enough for a dedicated worker because the renderer is already the
untrusted side (ADR 0010) and the worker needs no privilege the page does not
have. It must not touch the page's memory: `Value` is `Rc`-based and not
`Send` (ADR 0045 says the same of `SFPage`), so nothing crosses by reference.
The worker thread owns its `Interpreter` exclusively for its whole life; the
thread is created for it and is never handed to the engine thread.

Thread confinement (ADR 0045) is not weakened: that rule is about `sf_*` and
the `SFEngine`/`SFPage` handles, and a worker never crosses the ABI. There is no
`sf_worker_*` call in v1, and `SFPage` never holds a worker (ADR 0046: one
backend per page, and a worker is not a page).

The service worker needs a process because it must outlive the renderer that
registered it. It reuses the renderer binary behind a role flag
(`swiftforge-renderer --worker-host`), so there is no new executable, and the
spawn, seatbelt profile and limits path in `swiftforge-browser` is the one
already proven for a renderer. One host process per origin: two origins never
share an `Interpreter`, which keeps the origin partition of ADR 0010 true for
background scripts too.

Test: `terminate_stops_a_worker_that_never_returns`,
`a_navigating_document_terminates_its_workers`,
`a_registration_outlives_the_tab_that_made_it`.

### D3. The message channel carries a clone, not a string

`postMessage` takes a structured-clone **subset**, encoded by `clone.rs` into a
self-describing byte buffer:

| Encodes | Refuses with `DataCloneError` |
| --- | --- |
| `null`, `undefined`, `true`/`false`, finite numbers and `NaN`/`±Infinity`, strings | functions, symbols, `Promise`, `WeakMap`/`WeakSet` |
| arrays (dense, any nesting) | any host object: DOM node, canvas, `Event`, `ArrayBuffer` view over a transferred buffer |
| plain objects and their own enumerable string keys | accessors, proxies, objects with a prototype that is not `Object.prototype` |
| `Date` (as milliseconds), `RegExp` (as source and flags), `Error` (as name, message) | cycles wider than the encoder's 64-deep stack |
| `ArrayBuffer`/typed arrays as length plus bytes | a transfer list (`postMessage(msg, [..])`) |

Strings only would break every real caller: `postMessage({type: 'render',
payload})` is the shape a framework uses, and React's scheduler reaches for
`MessageChannel` when it can. A clone subset is real behaviour, and each row of
the table is one test.

Not in v1, and named as missing rather than faked: `MessagePort` and
`MessageChannel` (a port is a second channel with its own lifetime and its own
close rule), transfer lists (a transferred `ArrayBuffer` has to be detached in
the sender's realm, which needs the arena ADR 0050 step 2 builds),
`SharedArrayBuffer` (it needs a memory model, not a channel), and `Atomics`.

Tests: `a_message_crosses_as_a_plain_object_and_keeps_its_shape`,
`a_function_in_post_message_is_a_data_clone_error`,
`a_typed_array_travels_as_bytes_and_does_not_alias`.

### D4. The page and the worker talk `postMessage`; the crate talks messages

`swiftforge-workers` declares the facts it needs and nothing more, the recipe of
ADR 0048 and ADR 0051:

```rust
pub trait Host {
    /// Run `task` at the worker's next task boundary (the page's own clock
    /// decides what "next" means, so an ordering test is possible).
    fn schedule_task(&self, delay_ms: f64, callback: Value);
    /// A fetch from inside the worker, brokered like a page's.
    fn fetch(&self, url: &str) -> Result<Vec<u8>, String>;
    /// The clock `performance.now` reads.
    fn now_ms(&self) -> f64;
    /// A message for the page (or the browser, for a service worker).
    fn post_to_owner(&self, bytes: Vec<u8>) -> Result<(), String>;
}
```

The crate depends on `swiftforge-js` (the `Interpreter`, `Value`, `Context`) and
`swiftforge-origin` (the registration and its scope check). It does not depend
on `swiftforge-webapi`, on `swiftforge-page`, or on `swiftforge-ipc`.
`swiftforge-webapi` depends on it to build `new Worker`, `swiftforge-browser`
depends on it to own the registrations, `swiftforge-renderer` depends on it to
host a worker thread. The edges point one way and no crate above it is named.

The one trap: `Link` (the renderer's pipe handle) is not `Send`, so a worker
thread never holds one. It sends through an `mpsc::Sender` to the serve loop,
which allocates the request id and owns the `Link`; the worker blocks on its own
receiver. The serve loop never blocks on the worker, or a page whose worker is
busy would stop answering the browser.

Test: `a_worker_fetch_goes_through_the_browser_broker_and_not_the_local_client`.

### D5. The registry moves to the browser process

`ServiceWorkerRegistry` stays where it is (`swiftforge-origin`), and the `Rc`
that owns it moves out of the renderer: `swiftforge-browser` holds one registry
per origin for the whole session, and the page's `navigator.serviceWorker`
becomes a proxy over three new IPC verbs.

```text
renderer → browser   RegisterWorker { request_id, script_url, scope, type }
                     GetRegistration { request_id, scope }
                     UnregisterWorker { request_id, scope }
browser → renderer   WorkerRegistered { request_id, registration_json }
                     WorkerRefused { request_id, kind }   // SecurityError | TypeError
```

The scope check, the origin check and the state machine still run in
`swiftforge-origin`; the browser is only the process that owns the result. This
fixes the contradiction in the module doc, and it fixes a second bug the current
code has: a registration made by one tab is invisible to the next, because the
`thread_local` died with the renderer.

A refused registration keeps the messages the page sees today: the same
`SecurityError` for a cross-origin script or scope, the same `TypeError` for a
scope outside the script's directory. The existing tests
(`swiftforge-webapi/tests/service_worker.rs`) move to the page path unchanged,
because they assert the page's answer, not where the registry lives.

Tests: `a_registration_made_in_one_tab_controls_a_later_document`,
`a_scope_outside_the_script_directory_is_a_type_error`,
`a_cross_origin_script_is_a_security_error`.

### D6. Fetch interception runs in the browser broker, with a deadline

Every network request already passes one point: `swiftforge-browser/src/pump.rs`
answers `RequestResource { request_id, url, kind, credentials, referrer }` and
the top-level `Navigate`. That is where a controlled request is recognized —
the request's origin, then the longest registration scope whose path contains
the URL.

```text
browser  → worker host   FetchEvent { request_id, url, method, mode,
                                       destination, headers }
worker   → browser       FetchResponded { request_id, status, headers, body }
                         FetchFallback { request_id }        // no respondWith
                         FetchRejected { request_id, reason } // respondWith threw
```

The worker runs `dispatch('fetch')` with one listener table, as any event. If
`respondWith` is never called, the browser serves the request from the network:
that is what the spec says, and it is the difference between "no worker" and
"a worker that does not answer". A `respondWith` received after the event has
been answered is ignored and logged, not applied to the wrong request.

**A stalled worker must not become a stalled tab.** Three bounds:

- **Deadline.** The browser holds 5 000 ms per intercepted request. At expiry
  the event is marked failed, the frame's `respondWith` is ignored, the request
  goes to the network, and the page gets a `Console` line naming the worker and
  the URL. No page is held open by a worker that never answers.
- **Crash.** A worker host that dies makes its registration `Redundant` in the
  registry, so the next request is not intercepted at all. The tab loads from
  the network, and the shell shows the crash as it already does for a renderer
  (ADR 0010), naming a worker rather than a tab.
- **Idle.** A host with no event for 30 s is asked to exit; the registration
  survives in the browser's registry, and the next event starts a fresh host
  and runs `activate`'s install path again. A worker's in-memory state is not
  durable, and pretending otherwise would be a lie about persistence.

Tests: `a_controlled_request_is_answered_by_the_workers_fetch_event`,
`a_worker_that_never_calls_respond_with_falls_back_to_the_network`,
`a_stalled_worker_loses_the_request_at_the_deadline_and_the_page_still_loads`,
`a_dead_worker_host_leaves_the_registration_redundant_and_the_page_loads`,
`an_intercepted_response_never_crosses_an_origin_boundary`.

### D7. The code lives in one new crate, one family

| Crate | Row for the map | Lines (estimate) |
| --- | --- | --- |
| `swiftforge-workers` | Web Workers and service workers: the worker global scope, the message clone, the fetch event | ~1 800 in 6 files |

Files, each under the 1000-line rule: `lib.rs` (the `Worker` object, `new
Worker`, `install`), `host.rs` (the trait, no logic), `global.rs` (the worker
scope's globals), `clone.rs` (the format and its refusals), `dedicated.rs` (the
thread, its lifetime, `terminate`), `service.rs` (the fetch event and
`respondWith`). The registry stays in `swiftforge-origin`, where it is today.

`swiftforge-webapi/src/service_worker.rs` (268 lines) shrinks to the proxy of
D5 and the `install` call; it does not grow. `swiftforge-js` gains nothing: a
worker is an `Interpreter`, not a second VM.

Test: `cargo test -p swiftforge-workers` has at least one test per line of the
tables above, and `wc -l` on the new crate stays under 20 000.

## Alternatives

- **Run the worker on the engine's thread, interleaved with the page.** No new
  threading, and one `Interpreter` per worker still. Rejected: a worker's whole
  purpose is to keep a long computation off the page's path; interleaving makes
  `postMessage` a scheduling trick and a busy worker still freezes the tab.
- **A process per worker, dedicated ones included.** The cleanest isolation, and
  it matches Chrome for service workers. Rejected for v1 on cost: a `new
  Worker` in a loop would spawn a process per call, and the spawn path has a
  crash page, a PID and a seatbelt profile per worker.
- **Strings only.** One encoder line instead of a format. Rejected: it breaks
  the first real caller and makes `postMessage({..})` a silent `"[object
  Object]"`.
- **Keep the registry in the renderer and let it answer from a cache.** No IPC
  verbs. Rejected: the renderer would be the side that says "serve this
  offline", which the registry's own doc forbids, and a tab's registrations
  would still die with the tab.
- **Give `swiftforge-workers` the whole `WebState`.** Cycle: `swiftforge-webapi`
  installs the global. Rejected for the reason ADR 0048 gives.

## Consequences

- `navigator.serviceWorker` keeps its current answers and gains one: a
  registration now survives the document that made it, and the browser is the
  side that decides a request is controlled.
- A page gets real `Worker`, `postMessage` and `terminate`, with the clone
  limits written down. `docs/standards/parity.md` rows 3.8 and 3.10 move from
  "registration only" to "runs", with the test names, and the rows that stay
  missing (`MessagePort`, transfer lists, `SharedWorker`, push, Background
  Sync) get their own line rather than a general "workers absent".
- The renderer gets a thread per dedicated worker. The node, memory and CPU
  limits of ADR 0010 count the worker's allocations under the same target, or a
  worker becomes a way around the page's budget.
- `swiftforge-browser` grows a second role for a spawned process. The crash
  path is shared, but the shell's crash page must say "worker" and not "tab",
  or a dead worker looks like a dead page.
- No `sf_*` call is added. The ABI does not expose workers in v1; the shell
  cannot start one, and nothing in the app changes.
- **What this does not fix.** No push notifications, no Background Sync, no
  WebSocket inside a worker, no worker for a `file:`/`data:` origin (opaque
  origins refuse registration already), no persistence of a worker's memory
  across an idle exit, and no `test262`/WPT run for the worker global. Those are
  rows, not promises.

## References

- `rust/crates/swiftforge-webapi/src/service_worker.rs` — the binding that says
  what it cannot do.
- `rust/crates/swiftforge-origin/src/service_worker.rs` — the registry and the
  scope rule.
- `rust/crates/swiftforge-browser/src/pump.rs` — the `RequestResource` arm, the
  interception point.
- `rust/crates/swiftforge-renderer/src/brokered.rs` — the fetched-a-resource
  path a worker's `fetch` reuses.
- `rust/crates/swiftforge-ipc/src/message.rs` — `ToTarget`/`FromTarget`, the
  envelope a worker id rides in.
- `docs/decisions/0010-process-isolation-and-origin-model.md` — D2 roles, D6
  sandbox, phase 4.
- `docs/decisions/0048-a-family-takes-only-the-host-state-it-needs.md` — the
  `Host` trait recipe.
- `docs/standards/parity.md` — 3.8 and 3.10, step 11.
