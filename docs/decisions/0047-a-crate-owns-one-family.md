# 0047 — A crate owns one family

Status: accepted (2026-12-10).

## Context

A review found two crates whose row in the repository map could not be true in
one line. `swiftforge-webapi` was 20 217 lines and carried the DOM bindings plus six
unrelated Web API families: canvas 2D, WebGL 1, Web Audio, media elements,
IndexedDB/OPFS/Cache Storage, and selection. `swiftforge-js` was 26 784 lines
and carried a WebAssembly decoder and VM next to the JavaScript engine.

AGENTS.md rule 6 kept every file under 1000 lines, and the tree obeyed it. The
crate still grew sideways, because the rule is about the file, not the crate.
The map row is what a reader uses to find code, and a row that lists five
families tells them nothing.

The same review named WebSocket. There is none in the tree: no binding, no
module, no test. `docs/plans/chrome-parity.md` lists a websocket test as a step
still to build. A finding that names a capability must name its file.

## Decision

**A crate owns one family, and its map row names that family in one line**
(AGENTS.md rule 7). When a crate gains a second family, the second moves out,
and the dependency edge points one way.

Two families moved here, because each had a one-way edge available:

- **Canvas 2D and WebGL 1 → `swiftforge-canvas`** — 3 599 lines in 11 files
  (`lib.rs` 209, `context.rs` 652, `state.rs` 383, `text.rs` 211, `image.rs`
  136, `gradient.rs` 163, `registry.rs` 63, `webgl/` 1 782). It owns the
  surfaces, the rasteriser calls, the JS context objects and the WebGL subset.
  It depends on `swiftforge-dom`, `swiftforge-js`, `swiftforge-text`,
  `swiftforge-css` and `tiny-skia`; it does not depend on `swiftforge-webapi`.
  The one thing it needs from the bindings — which document a wrapped node
  belongs to — arrives through `NodeAccess`, a two-method trait this crate
  defines and the bindings implement in `dom/canvas_handle.rs`. The JS wrapper
  layout (`__nodeId`/`__docKey`) stays with its owner.
- **WebAssembly → `swiftforge-wasm`** — 1 937 lines (`lib.rs` 315, `decode.rs`
  629, `exec.rs` 992). WebAssembly is a Web API, so the host that owns a page
  installs it: `swiftforge-webapi` calls `swiftforge_wasm::install` from
  `WebContext::install_globals`, which runs for the main document and for every
  iframe. `swiftforge-js` no longer names it. The moved code needs four items
  that were crate-private (`get_member`, `take_error_value`, `gc::function`,
  and a new `define_global`); each is public now, and its doc comment says why.

Tests: every assertion moved with its code and none changed.
`swiftforge-js/tests/wasm.rs` became `swiftforge-wasm/tests/wasm.rs`; its setup
calls `install`, because the crate owns the global now.
`swiftforge-canvas` has no test files of its own on purpose: the canvas and
WebGL suites already run through the page
(`swiftforge-webapi/tests/canvas_context.rs`, `tests/webgl.rs`,
`swiftforge-page/tests/canvas.rs`), which is the normal engine path. A new
`swiftforge-webapi/tests/wasm.rs` pins the host install: a page still sees
`WebAssembly` and runs a module through `WebContext`.

Sizes after the change: `swiftforge-webapi` 16 889 lines, `swiftforge-js`
24 858.

## What did not move, and why

`swiftforge-webapi` still holds IndexedDB, OPFS, Cache Storage, Web Audio, media
elements, selection, observers, forms and permissions. Each reads and writes
`WebState`, the single host state object (timers, origin, fetcher, selection
map, observer registry), and the DOM handle calls into it. A family crate that
needs `WebState` would depend on `swiftforge-webapi` while `swiftforge-webapi`
calls it, which Cargo refuses as a cycle.

The split therefore needs a separate change that moves each family's own state
behind a small host surface the family owns — the `NodeAccess` shape, one
family at a time. A forced move in this change would have moved the files and
then failed to build.

IndexedDB has since left that way: `swiftforge-indexeddb` declares a two-method
`Host` trait and `swiftforge-webapi` implements it for `WebState` (ADR 0048).
The same recipe applies to the families still named here.

## Alternatives

- **Leave the crates and record the size.** Rule 6 is met, but the map row keeps
  lying and the next feature lands in the same crate.
- **One crate per API name** (`swiftforge-webgl`, `swiftforge-webaudio`, …).
  Twelve manifests of four lines plus a dependency surface per name; ADR 0044
  already rejected that as noise at this size. A family is a topic, not a method
  name: canvas and WebGL paint through the same surface and share the registry.
- **Keep WebAssembly in the engine behind a feature.** Cargo cannot express
  `swiftforge-js` depending on `swiftforge-wasm` while `swiftforge-wasm` uses
  the interpreter, and a feature flag would compile the VM into every embedder
  that asked for it.

## Consequences

- Rule 7 makes a crate row that needs two lines a defect, not a style choice.
- A host that forgets `swiftforge_wasm::install` has no `WebAssembly`; the
  webapi test fails loudly instead of a page failing silently.
- `swiftforge-page` and `swiftforge-ffi` needed no change: the page builds the
  interpreter and calls `install_globals`, which installs the global for it.
- `AGENTS.md`, `docs/architecture/overview.md` and the WebAssembly row in
  `docs/standards/js.md` name the new crates.
