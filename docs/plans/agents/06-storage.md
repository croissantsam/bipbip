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
| **The registry belongs to the browser process** (ADR 0058, D5): `swiftforge_origin::ServiceWorkerStore` is the store, `swiftforge_webapi::service_worker::ServiceWorkerHost` is what a page reaches, `swiftforge-browser::Session` owns one store and answers `RegisterWorker`/`GetRegistration`/`ControllerFor`/`ActivateWorker`/`UnregisterWorker`, and the renderer asks over its pipe. A host that cannot answer rejects instead of reading as an empty registry, and the in-process backend installs the same store | `swiftforge-webapi/tests/service_worker.rs::a_registration_made_in_one_tab_controls_a_later_document`, `swiftforge-renderer/tests/service_worker_tabs.rs::a_registration_made_in_one_tab_controls_a_later_document`, `swiftforge-webapi/tests/service_worker.rs::a_browser_that_cannot_answer_is_not_an_empty_registry`, `swiftforge-renderer/src/service_worker.rs::tests::a_dead_pipe_is_not_an_empty_registry`, `swiftforge-ffi/src/backend.rs::tests::an_in_process_page_registers_into_the_engines_store` |
| `swiftforge-webapi/src/context/install.rs` split (2029 → 806 + eleven `install/` modules) | `cargo test -p swiftforge-webapi` unchanged and green |

A new global set goes in a new `install/<name>.rs` module, one file plus one call
in `install_globals` (`install.rs`); `install/isolation.rs` is the last one added.

A dedicated `Worker` landed on 2026-12-11 in `swiftforge-webapi/src/worker.rs`:
a second realm with `postMessage`, `onmessage`, `terminate`, a structured clone,
`setTimeout`/`setInterval` on its own clock, `importScripts`, `fetch`, module
workers with their `import`s, and one shared `SharedArrayBuffer` with the page
(`swiftforge-webapi/tests/worker.rs`, 17 tests). Imported scripts —
`importScripts` and a module worker's `import` — follow the same CORS,
mixed-content and `connect-src` rules as `fetch`; a cross-origin script without
`Access-Control-Allow-Origin` is refused and its body never runs. The realm runs on a thread of
its own and fetches its script there, so neither a loop nor a slow server
blocks the page (`a_looping_worker_does_not_block_the_page`,
`a_slow_worker_script_does_not_block_the_constructor`). Limits: no shared or
nested worker, no Worklets, no typed array over a shared buffer as a message, no
`AbortController` or streaming in a worker's `fetch` (it follows the page's CORS,
mixed-content and `connect-src` rules), no per-worker process, and the worker's scripts use the engine transport rather than the
page's injected fetcher. The matrix in `compat.md` says so.
It is **not** the service worker below: intercepting a `fetch` still needs a
worker global inside the fetch path.

## Work, in this order

1. **A worker script that runs, and `fetch` interception.** D5 is done
   (2026-12-11): the registry is the browser's, and a registration survives the
   tab that made it. The broker's half of D6 is done too: a controlled request
   is offered to its worker before the network, and falls back when no worker
   answers (`swiftforge-browser/src/service_workers.rs::ServiceWorkers::intercept`,
   `swiftforge-renderer/tests/service_worker_fetch.rs`). The honest gap that
   remains: `register()` still installs and activates with no worker global
   scope, so nothing can `respondWith` and `postMessage` is absent. Two pieces,
   in order: a worker global scope in the renderer that loads the script through
   the broker (ADR 0058 D1/D2, the new `swiftforge-workers` crate); a worker host
   process    per origin that implements `FetchInterceptor` over the pipe (D6). The
   deadline is done: a silent worker loses the request at 5 s and the network
   answers, without the browser ever waiting on it.
   **The page-side half is done (2026-12-11)**, inside `swiftforge-webapi`
   (`src/service_worker/runtime.rs` and `event.rs`) instead of the planned
   `swiftforge-workers` crate, because the realm is the same family as
   `navigator.serviceWorker` and no second crate was needed for one realm: the
   script runs on its own thread with the worker globals, `install` and
   `activate` dispatch, and a page `fetch()` in the scope is answered by
   `respondWith`, or goes to the network when the worker declines
   (`tests/service_worker_script.rs::a_worker_script_runs_and_answers_the_fetch_with_respond_with`,
   `a_cached_response_answers_the_fetch_with_the_network_off`,
   `a_worker_that_does_not_answer_leaves_the_request_to_the_network`). Still to
   Done too (2026-12-11): the worker outlives its document (one registration
   per origin in the process; it starts on the first request it must answer, or
   at activation when the page has a fetcher) and the renderer answers a
   navigation's document query from the running worker
   (`swiftforge-renderer/tests/service_worker_script.rs` drives the whole path
   with the browser's network refusing every URL). The shell's load path asks the worker
   before the network (`RemotePage::load_url`/`begin_load` →
   `Session::service_worker_document`), so a reload works with no network
   (`swiftforge-renderer/tests/service_worker_reload.rs::a_reload_is_answered_by_the_worker_with_the_network_off`).
   The broker also decides for pipeline subresources: it offers every
   `RequestResource` to the worker (`ServiceWorkerFetch`/`ServiceWorkerFetchAnswer`)
   and the renderer answers from the running realm, so a script or an image
   comes from the worker with the network off
   (`swiftforge-renderer/tests/service_worker_subresource.rs`). The browser now owns a worker host process per origin
   (`swiftforge-worker-host`), so a worker outlives the tab
   (`swiftforge-renderer/tests/service_worker_host.rs::the_worker_answers_after_the_tab_that_used_it_is_gone`).
   Still to do: a shared host registry in the C ABI so the shell uses it across
   tabs, a sandbox profile for the host, postMessage over the host protocol,
   and the page's own `fetch()` through the broker.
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
