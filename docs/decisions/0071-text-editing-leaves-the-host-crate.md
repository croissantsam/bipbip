# 0071 — Text editing leaves the host crate, and the host crate names what it keeps

Status: accepted (2026-12-11). Implemented: the map row, this queue, move 1
(2026-12-11) — `swiftforge-editing` exists at 1 036 lines, and the host crate
measured 29 996 lines after it (`src/` 17 860 + `tests/` 12 136) — and move 5
(2026-12-12) — `swiftforge-device` exists at 1 055 lines, and the host measured
16 996 lines of `src` after it, with no `tests/`. The figures keep moving while
other work lands in that crate. The host keeps no re-export of an old name:
every caller names the new crate. Moves 2, 3, 4, 6 and 7 are not started; move 2
is blocked on two seams, named below. ADR 0075 already took the host's binding
tests out of the crate, which puts it inside the cap before move 2. Each move is
its own change with its own tests.

## Context

Rule 7 says a crate holds the one family its row in
`docs/engineering/crate-map.md` names in one line. Rule 8 counts the crate's
own `.rs` lines in `src/` and `tests/` against the crate cap in
`docs/engineering/rust-guidelines.md`.

Measured on 2026-12-11, `swiftforge-webapi` is **30 801** lines: `src/` 18 821
and `tests/` 11 980. The tree moves under that figure, because other work edits
the same crate on the same day; the per-file counts below are what each move
gives back. The map row named DOM bindings, events, timers, the event loop,
frames, forms and observers, and the crate also held, unnamed:

| What it holds | Lines |
| --- | --- |
| text editing (`src/editing/`) | 1 033 |
| a dedicated worker and its fetch (`worker.rs`, `worker_fetch.rs`, `messaging.rs`) | 1 217 |
| the service worker (`service_worker.rs`, `src/service_worker/`) | 1 591 |
| the WebSocket page object (`websocket.rs`) | 459 |
| the device APIs (`permissions`, `notifications`, `geolocation`, `clipboard`, `fullscreen`, `picture_in_picture`) | 1 016 |
| the WebGPU binding (`webgpu.rs`, `src/webgpu/`) | 1 087 |
| the observers (`observers.rs`) | 597 |

ADR 0051 and ADR 0052 moved five families out and said the recipe works. ADR
0053 paid part of the JavaScript crate's residue the same way. This crate is the
one that grew instead, because each new web API landed in it: the row was not
kept true, and so nothing showed that the family was in the wrong crate.

**Text editing goes first, because it needs no trait.** `src/editing/` reads no
`WebState`, no `WebContext` and no `Interpreter`: it takes a `Document`, a
`NodeId`, a `doc_key` and, where an event must fire, a dispatch closure the
caller passes. Its only crate dependency is `dom::SharedDom`, which is already
`Rc<RefCell<Document>>`. Every other candidate must first declare the host facts
it reads.

## Decision

**`swiftforge-webapi` keeps one family: the page host. It turns the names a page
uses into calls on the crates below, and owns no web API of its own. The
families still inside it leave, in the order below, and a new API family never
lands there again.**

The queue, with the tests that leave in the same change. A test that drives
`WebContext` to check what a page sees tests the binding, so it stays; a test
that checks the family's own rules moves with it.

| # | Move | To | `src` | `tests` | Total | Crate after |
| --- | --- | --- | --- | --- | --- | --- |
| — | today | — | 18 821 | 11 980 | 30 801 | 30 801 |
| 1 | text editing | `swiftforge-editing` | 1 033 | 435 | 1 468 | 29 333 |
| 2 | worker, `messaging`, `worker_fetch` | `swiftforge-worker` | 1 217 | 958 | 2 175 | 27 158 |
| 3 | service worker | `swiftforge-service-worker` | 1 591 | 748 | 2 339 | 24 819 |
| 4 | WebSocket page object | `swiftforge-websocket` | 459 | 307 | 766 | 24 053 |
| 5 | device APIs | `swiftforge-device` | 1 016 | 401 | 1 417 | 22 636 |
| 6 | WebGPU binding | `swiftforge-webgpu` | 1 087 | 702 | 1 789 | 20 847 |
| 7 | observers | `swiftforge-observers` | 597 | 1 050 | 1 647 | 19 200 |

After move 7 the crate is 19 200 lines, inside the cap.

**The `tests` column above is superseded by ADR 0075.** It assumed a family's
tests leave with it. Measured: every one of the 12 230 test lines of this crate
drives `WebContext` or `WebState`, so no test can leave with a family. ADR 0075
moves them to `swiftforge-host-tests`, and the host is then inside the cap
without a single family move.

**Move 2 is blocked, and move 3 waits for it.** The worker family does not only
read the host: its thread *builds* one. `realm_thread` calls `WebContext::new()`
and runs the worker's script through `EventLoop::run` and
`run_module_source` — the host's realm machinery, with no crate below it — and
its `fetch` (`worker_fetch.rs`) uses the CORS, mixed-content and preflight rules
of `context/install/fetch_policy.rs`, which no crate below owns either. Moving
the worker out therefore needs two seams first: a realm the host hands to the
family (a factory the worker thread calls, carrying plain data only), and an
owner for the fetch policy below both. Each is its own decision, so the queue
can go on with the moves that need neither, in this order: device APIs (5), the
WebSocket object (4), observers (7), the WebGPU binding (6).

Move 1 is done. The host crate measured 29 996 lines after it, not the 29 333
this table predicted, because other work added lines to the same crate on the
same day; the 1 468 lines the move gives back are the ones counted above.
`swiftforge-editing` is 1 036 lines: the 1 033 that moved plus the `SharedDom`
alias and its comment. The tests of the
families that left under ADR 0051 and ADR 0052 (`indexed_db.rs`, `opfs.rs`,
`cache_storage.rs`, `media.rs`, `webaudio.rs`, `selection.rs`, 1 630 lines) stay
in the host crate, because they install a family through `WebContext` and check
what the page sees; they are binding tests, and they are counted in the running
total above.

**Move 5, as the recipe, when the family does read the host.** The six files
(`permissions.rs`, `notifications.rs`, `geolocation.rs`, `clipboard.rs`,
`fullscreen.rs`, `picture_in_picture.rs`) move to a new crate
`swiftforge-device`, which declares one `Host` trait for the facts they cannot
know themselves:

```rust
pub trait Host {
    fn origin_key(&self) -> String;
    fn permissions(&self) -> &RefCell<Permissions>;
    fn fullscreen(&self) -> &RefCell<Option<(usize, NodeId)>>;
    fn schedule_task(&self, callback: Value);
    fn elapsed_ms(&self) -> f64;
    fn wrap_node(&self, doc_key: usize, node: NodeId) -> Value;
    fn fire_at_document(&self, interp: &mut dyn NativeHost, doc_key: usize, kind: &str);
    fn picture_in_picture_element(&self) -> Option<NodeId>;
    fn leave_picture_in_picture(&self, doc_key: usize, node: NodeId);
}

pub fn install<H: Host + 'static>(interp: &mut dyn NativeHost, page: &Rc<H>, navigator: &Value);
```

`WebState` implements it in `swiftforge-webapi/src/device_host.rs` (98 lines),
which is also where the two `WebContext` accessors of the fullscreen element
live, because they read the host's own field. The crate depends on
`swiftforge-dom` and `swiftforge-js` alone: the media element that holds
picture-in-picture is reached through the trait, so the family never names
`swiftforge-media`. The permission state (`Permissions`) moves with the family
and the host keeps the field, handing it over through `Host::permissions`, so an
origin's answers outlive one prompt and die with the document. The free
functions are generic over `H: Host`, not `&dyn Host`, so a caller that already
holds `Rc<WebState>` passes it as it is.

**Move 1, as the recipe, when the family reads nothing.** `src/editing/` moves
verbatim to a new crate `swiftforge-editing`, with this public surface:

```rust
type Dispatch<'a> = &'a mut dyn FnMut(&str, &[(&str, &str)]);

pub struct Caret { pub text: NodeId, pub offset: usize }
pub fn utf16_len(s: &str) -> usize;
pub fn is_text_control(d: &Document, node: NodeId) -> bool;
pub fn editable_root(d: &Document, node: NodeId) -> Option<NodeId>;
pub fn contenteditable_value(d: &Document, node: NodeId) -> &'static str;
pub fn control_value(d: &Document, node: NodeId) -> String;
pub fn set_control_value(d: &mut Document, node: NodeId, value: &str);
pub fn control_selection(doc_key: usize, node: NodeId, len: usize) -> (usize, usize, &'static str);
pub fn set_control_selection(doc_key: usize, node: NodeId, start: usize, end: usize, direction: &str, len: usize);
pub fn set_caret(doc_key: usize, node: NodeId, offset: usize, len: usize);
pub fn value_replaced(doc_key: usize, node: NodeId, len: usize);
pub fn place_caret(doc_key: usize, root: NodeId, text: NodeId, offset: usize);
pub fn place_selection(doc_key: usize, root: NodeId, anchor: Caret, focus: Caret);
pub fn clear_caret(doc_key: usize, root: NodeId);
pub fn caret_in(d: &Document, doc_key: usize, root: NodeId) -> Option<Caret>;
pub fn selection_in(d: &Document, doc_key: usize, root: NodeId) -> Option<(Caret, Caret)>;
pub fn apply_key(dom: &SharedDom, doc_key: usize, node: NodeId, key: &str, dispatch: Dispatch) -> bool;
pub fn insert_text(dom: &SharedDom, doc_key: usize, node: NodeId, text: &str, dispatch: Dispatch) -> bool;
pub fn exec_command(dom: &SharedDom, doc_key: usize, node: NodeId, command: &str, value: &str, dispatch: Dispatch) -> bool;
pub fn compose(dom: &SharedDom, doc_key: usize, node: NodeId, text: &str, commit: bool, dispatch: Dispatch) -> bool;
```

The crate depends on `swiftforge-dom` and nothing else. The per-thread selection
caches stay inside it: they are keyed by document and node and are this
family's state, not the host's.

**No re-export.** The host does not re-export the family under its old name.
A page of code that reads `swiftforge_webapi::editing::apply_key` would claim
the family still lives in the host, which is the thing this ADR moves. Its six
callers in the host (`dom/handle/{call,calls,get,set}.rs`, `forms.rs`,
`selection_host.rs`), the three tests and the two files in `swiftforge-page`
name `swiftforge_editing` directly; the one place where the short name reads
better (`page/src/interactive/editing.rs`, which calls it a dozen times) adds
`use swiftforge_editing as editing;`. `swiftforge-page` takes its own one-way
dependency on the crate rather than borrowing it through the host.

## Consequences

- Move 5 kept every test name too: `tests/notifications.rs` (2),
  `tests/clipboard.rs` (2) and `tests/geolocation.rs` (4) drive `WebContext`
  still, and only their import line names the new crate; the page's
  `tests/permissions.rs` (4) and `tests/fullscreen.rs` (2) did not change at
  all. The host crate went from 17 881 to 16 996 lines of `src`, and the 1 016
  lines that left came back as 1 055: the `Host` trait, its comments and the
  `Settle` alias made public, which is the shape a moved family needs.
- Move 1 kept every test name: `tests/contenteditable.rs` (9),
  `tests/input_events.rs` (2) and `tests/text_control_selection.rs` (2) drive
  `swiftforge_editing` now, and none of their bodies changed. The three `pub(super)` helpers of the family became
  `pub(crate)`, because the module is now a crate root and `super` has no
  meaning there; that is a visibility keyword, not a behaviour change.
- The new crate depends on `swiftforge-dom` alone. It declares no `Host` trait,
  because it read nothing from the host: the document it edits is the handle
  the bindings already hold.
- The map row of `swiftforge-webapi` now names the page host and only the page
  host. It says what the crate still holds and points here, so the residue is
  visible instead of passing as a design choice.
- The cap is not met by move 1. It is met by move 7; every intermediate state is
  over the cap, which rule 8 forbids to grow and allows to shrink. No move adds
  lines to this crate.
- Each move keeps its tests unchanged, as ADR 0051, 0052 and 0053 did: the test
  names are the contract.
- `swiftforge-webgpu` gains the binding that installs it (move 6), so the
  family and the code that puts it on a page live in one crate, and the edge
  runs one way: the host calls the crate, never the reverse.
- A new web API family starts in its own crate with its own map row. The host
  crate only implements the trait and installs the object.

## Alternatives

- **Move the service worker first.** It 1 591 lines, the largest of the family
  sources, but `service_worker/host.rs` already holds a `ServiceWorkerHost`, and
  the runtime calls `worker::encode`, `worker::decode` and `messaging`: the move
  would drag the worker family with it (2 339 lines of `src` and tests) in one
  change, which is two families in one decision. It is move 3, after the worker
  leaves.
- **Move the tests out instead of the code.** The tests that drive
  `WebContext` would need a host-free harness, which is a second implementation
  of the host: the numbers would close and the coverage would not move.
- **Split `swiftforge-webapi` in two halves of the same family.** It is one
  family (the page host) in one crate; two crates would make a second catch-all
  with a new name, which is what ADR 0047 exists to stop.
- **Keep the crate over the cap and record it.** Rule 8 names the crate as debt,
  and a debt with a proven recipe and no queue is the state that produced it.
