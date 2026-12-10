# Stream 06 — storage and background work (plan step 11)

Mission: a page that works offline and off the main thread — service workers,
Cache Storage, a file system, and the isolation headers that make shared memory
legal.

Own: new `swiftforge-webapi/src/{service_worker,cache_storage,opfs}.rs`,
`rust/crates/swiftforge-origin/**`, new
`swiftforge-webapi/tests/{service_worker,cache_storage,opfs}.rs`, new
`swiftforge-page/tests/coop.rs`.

Do not touch: `swiftforge-js` (stream 03 owns `SharedArrayBuffer`/`Atomics`),
`swiftforge-net` (stream 05), `swiftforge-ffi`, the shell.

## Work, in this order

1. **Cache Storage**: `caches.open`, `put`, `match`, `delete`, partitioned by
   origin.
   Test: `swiftforge-webapi/tests/cache_storage.rs::a_put_entry_is_read_back_by_its_request`.
2. **Service Worker registration and fetch interception**, storage in the
   browser process, one worker per origin.
   Test: `swiftforge-webapi/tests/service_worker.rs::a_cached_response_answers_the_fetch_with_the_network_off`.
   Needs a broker message: coordinate with stream 05 before adding one.
3. **COOP/COEP and cross-origin isolation.**
   Test: `swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`.
   Needs `SharedArrayBuffer` from stream 03.
4. **OPFS / File System Access**: a written file survives into a later document
   of the same origin.
   Test: `swiftforge-webapi/tests/opfs.rs::a_written_file_is_read_back_in_a_later_document`.
5. **Quota and eviction**: a write past the quota is refused and changes
   nothing. Reuse the Web Storage quota pattern in `storage_quota.rs`.
6. **Background Sync / Push** last: they need the notification path from stream
   07.

## Traps

- Storage lives in the browser process, not the sandboxed renderer. A renderer
  asks; the browser answers.
- One origin never reads another's entries. Add that test the moment the first
  `get` exists.
- `sessionStorage` does not cross a tab; Cache Storage does. Keep the budgets
  separate, as Web Storage already does.

## Commands

```sh
cargo test -p swiftforge-webapi --test cache_storage
cargo test -p swiftforge-webapi --test service_worker
cargo test -p swiftforge-page --test coop
```

## Done when

- Each test drives the API from page script through the normal bindings.
- `docs/security/threat-model.md` is **not** yours: send the lead the paragraph
  about the new storage surface and quotas.
