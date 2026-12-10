# 0048 — A family takes only the host state it needs

Status: accepted (2026-12-10).

## Context

ADR 0047 split canvas/WebGL and WebAssembly out of `swiftforge-webapi` and
`swiftforge-js`, and left four families inside `swiftforge-webapi` because each
one reads and writes `WebState`, the single host state object. A family crate
that needs `WebState` would depend on `swiftforge-webapi` while
`swiftforge-webapi` installs it, which Cargo refuses as a cycle.

That diagnosis was right about the constraint and wrong about the size of the
step. IndexedDB does not need the whole object. It reads two things:

- the origin of the document making the call (`document_origin`), which decides
  the storage partition;
- a way to run a task later (`timers`), which is what makes `request.onsuccess`
  fire after the call that started it.

Everything else it touches is its own (the object graph, the key encoding, the
storage manager in `swiftforge-origin`).

## Decision

**IndexedDB moves to `swiftforge-indexeddb`, and the host surface it needs is a
trait it declares.** The trait is the split of `WebState` this family needs:

```rust
pub trait Host {
    fn origin(&self) -> Option<Origin>;
    fn schedule_task(&self, callback: Value);
}
```

`swiftforge-indexeddb` depends on `swiftforge-js` (values and the interpreter)
and `swiftforge-origin` (the origin partition and the quota). It does not depend
on `swiftforge-webapi`. The bindings implement the trait for `WebState` in
`swiftforge-webapi/src/indexed_db_host.rs` (26 lines), and
`WebContext::install_indexed_db` in `context/install.rs` builds the factory from
`Rc<dyn Host>`.

The five files moved verbatim (`git mv`): `lib.rs` (from `indexed_db/mod.rs`),
`database.rs`, `store.rs`, `request.rs`, `keys.rs`. The edits are the `use`
paths, the four `Rc<WebState>` types becoming `Rc<dyn Host>`, and two calls:
`require_origin` reads `host.origin()`, and `fire_later` calls
`host.schedule_task(task)` where it called `state.timers…schedule(0.0, None, …)`.

## Consequences

- `swiftforge-webapi` goes from 16 889 to 15 105 lines: the 1 822 lines of
  IndexedDB leave, the 26-line adapter and the installer arrive. The crate now
  answers "the page host layer".
- The tests did not move and did not change:
  `swiftforge-webapi/tests/indexed_db.rs`, `storage_origin.rs` and
  `storage_quota.rs` drive the binding through `WebContext` and
  `install_globals`, which is the normal engine path.
- The timer stays the page's, not a private one: an IndexedDB event and a
  `setTimeout(…, 0)` still keep the order a page sees, because `WebState`
  implements `schedule_task` over the same queue.
- The same pattern is now the recipe for the families that remain: the family
  declares the two or three facts it needs, the bindings implement them, and the
  dependency edge points one way. OPFS and Cache Storage have since left that
  way (ADR 0049); Web Audio and media elements need more (the fetcher, the page
  URL and the element registry), and selection needs the DOM wrapper contract.

## Alternatives

- **Give the crate the whole `WebState` behind a trait object.** One method
  `fn state(&self) -> &dyn Any` and a downcast: no compile-time surface, and the
  cycle would be back the day the family calls a DOM method.
- **Move `document_origin` and the timer queue into a shared host crate first.**
  Both fields are read by fetch, service workers, observers and media; the
  change would touch every family before any of them moved, which is the larger
  step ADR 0047 avoided on purpose.
- **Keep IndexedDB in `swiftforge-webapi`.** Rule 7 then names a debt that never
  gets paid, and the next storage feature lands in the host crate again.
