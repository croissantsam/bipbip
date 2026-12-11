# Stream 06 — storage and background work (plan step 11)

Mission: a page that works offline and off the main thread — service workers,
Cache Storage, a file system, and the isolation headers that make shared memory
legal.

Own: `swiftforge-webapi/src/{service_worker,cache_storage,opfs}.rs`,
`swiftforge-webapi/src/context/install.rs` and its `install/` modules,
`rust/crates/swiftforge-origin/**`, `rust/crates/swiftforge-ipc/**` for a worker
message, `swiftforge-webapi/tests/{service_worker,cache_storage,opfs}.rs`,
`swiftforge-page/tests/coop.rs`.

Do not touch: `swiftforge-js` (stream 03), `swiftforge-net` (stream 05),
`swiftforge-ffi`, `swiftforge-page/src/{interactive,scroll,a11y}.rs`, the shell.

## Status on 2026-12-10 — done

| Item | Test |
|---|---|
| Service worker registration, one per origin, scope at a path boundary, `ready`, `controller` | `swiftforge-webapi/tests/service_worker.rs::a_registration_is_read_back_for_its_origin`, `ready_settles_with_the_activated_registration`, `a_scope_outside_the_script_directory_is_refused`, `a_cross_origin_script_is_refused`, `an_activated_worker_controls_only_its_own_scope` |
| Cache Storage: `open`, `put`, `match`, `delete`, `keys`, per origin | `cache_storage.rs::a_put_entry_is_read_back_by_its_request`, `a_put_entry_is_never_served_to_another_origin`, `cache_storage_lists_matches_and_deletes_its_entries` |
| OPFS: a file survives into a later document, per origin, path climbing refused | `opfs.rs::a_written_file_is_read_back_in_a_later_document`, `another_origin_never_sees_the_file`, `a_path_that_climbs_out_of_the_tree_is_refused` |
| Quota: a write past the budget is refused and changes nothing; an opaque origin gets nothing; the budget is `SF_STORAGE_QUOTA_BYTES` | `opfs.rs::a_write_past_the_quota_is_refused_and_changes_nothing`, `an_opaque_origin_gets_no_files`, `cache_storage.rs::a_write_past_the_quota_is_refused_and_changes_nothing`, `an_opaque_origin_gets_no_cache_storage`, `swiftforge-origin/src/storage.rs::origin_limit_from_environment` |
| COOP/COEP: both headers make `crossOriginIsolated` true and only then does the page get `SharedArrayBuffer`; one header alone is not isolation | `swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`, `one_header_alone_is_not_isolation` |
| `swiftforge-webapi/src/context/install.rs` split (2029 → 806 + eleven `install/` modules) | `cargo test -p swiftforge-webapi` unchanged and green |

A new global set goes in a new `install/<name>.rs` module, one file plus one call
in `install_globals` (`install.rs`); `install/isolation.rs` is the last one added.

A dedicated `Worker` landed on 2026-12-11 in `swiftforge-webapi/src/worker.rs`:
a second realm with `postMessage`, `onmessage`, `terminate` and a structured
clone (`swiftforge-webapi/tests/worker.rs`, 4 tests). It shares the page's
thread, has no timers and no `importScripts`; the matrix in `compat.md` says so.
It is **not** the service worker below: intercepting a `fetch` still needs a
worker global inside the fetch path.

## Work, in this order

1. **A worker script that runs, and `fetch` interception.** This is the honest
   gap: `register()` installs and activates with no worker global scope, so
   nothing can `respondWith` and `postMessage` is absent. Four pieces, in order:
   a `NeedWorker`/`FetchIntercepted` message with an id in `swiftforge-ipc`; a
   worker global scope in the renderer that loads the script through the broker;
   `swiftforge-browser/src/*` to route it (now split, so cheap); the hook in
   `install/fetch.rs` that asks the worker first.
   Test: `service_worker.rs::a_cached_response_answers_the_fetch_with_the_network_off`.
2. **Storage eviction policy**, and the persistent-storage permission (the
   permission path is stream 07's and now works for a renderer page).
3. **`IndexedDB`** — the largest remaining store; a schema and a version model
   make it a decision before it is code.
4. **File System Access** (the picker is a shell prompt), then
   **Background Sync / Web Push** last.

## Traps

- Storage lives in the browser process, not the sandboxed renderer.
- One origin never reads another's entries.
- `sessionStorage` does not cross a tab; Cache Storage does. Keep budgets apart.

## Commands

```sh
cargo test -p swiftforge-webapi --test cache_storage --test opfs --test service_worker
cargo test -p swiftforge-page --test coop
cargo test -p swiftforge-origin
```

## Done when

- Each test drives the API from page script through the normal bindings.
- `docs/security/threat-model.md` is not yours: send the lead the paragraph on
  the new storage surface and the quotas.
- Every touched file is inside the file limit (`docs/engineering/rust-guidelines.md`).
