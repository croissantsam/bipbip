# 0049 — Origin-private storage gets its own crates

Status: accepted (2026-12-10).

## Context

ADR 0047 left OPFS and Cache Storage inside `swiftforge-webapi`, and ADR 0048
showed the way out of that: a family declares the small host surface it needs,
the bindings implement it, and the dependency edge points one way. IndexedDB
left first.

Both files were small but not trivial: `opfs.rs` built `navigator.storage` and the
file/directory handles, and `cache_storage.rs` built `window.caches`, `Cache`,
the response objects and the request keys. They share the
`swiftforge_origin::storage::StorageManager` (origin partition, quota, "a refused
write changes nothing"), and nothing else in the host crate calls them.

What they need from `WebState`:

- OPFS: the document origin, to name the origin partition.
- Cache Storage: the document origin, the document URL, and that URL resolved
  against a request, so `put('/a')` and `match('/a')` name one entry.

## Decision

**Two crates, `swiftforge-opfs` and `swiftforge-cache-storage`, each with its own
`Host` trait.** They are two API surfaces (a file system; the service-worker
cache), not one family, so rule 7 gives each its own crate rather than a shared
"storage" crate that would be a new catch-all.

```rust
pub trait Host { fn origin(&self) -> Option<Origin>; }            // opfs
pub trait Host {                                                   // cache storage
    fn origin(&self) -> Option<Origin>;
    fn document_url(&self) -> String;
    fn resolve(&self, url: &str) -> String;
}
```

`swiftforge-webapi` implements both for `WebState` in `src/storage_host.rs`; the
URL a key is built from comes from the same `resolve_against` that `fetch` and
`location` use, so the host cannot answer two different things for `'/a'`.

`WebContext::install_navigator` builds one `Rc<dyn Host>` per family and calls
`swiftforge_cache_storage::install` and `swiftforge_opfs::install`. Both files
moved verbatim (`git mv`); the edits are the `use` lines, the `Rc<WebState>`
types becoming `Rc<dyn Host>`, and three reads becoming trait calls
(`origin()`, `document_url()`, `resolve()`).

## Consequences

- `swiftforge-webapi` goes from 15 105 to 14 403 lines. The two crates are 332
  and 427 lines.
- The tests did not move and did not change:
  `swiftforge-webapi/tests/opfs.rs` (5) and `tests/cache_storage.rs` (5) drive
  the bindings through `WebContext` and `install_globals`.
- The per-thread `StorageManager` stays per surface, as before: OPFS and Cache
  Storage keep separate budgets, and the comment that says so moved with the
  code.
- Three families remain in the host crate: Web Audio, media elements and
  selection. They need more than a stored fact from the host (the fetcher, the
  element registry, the DOM wrapper contract), so each is a change of its own.

## Alternatives

- **One `swiftforge-storage` crate for both.** Two API surfaces in one crate, and
  the crate name would collide with Web Storage (`localStorage`), which stays in
  the host because it is per area, not per origin partition.
- **Let Cache Storage take the whole `page_url` string and resolve it itself.** A
  second URL-join implementation next to `fetch` and `location`, which is how
  `put('/a')` and `fetch('/a')` start to disagree.
- **Leave both in `swiftforge-webapi`.** Rule 7 then names a debt that already
  has a proven recipe.
