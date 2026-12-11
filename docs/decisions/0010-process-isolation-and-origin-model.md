# ADR 0010 — Process isolation, origin model, and target profile

Status: **Accepted**; phases 1–3 implemented, phase 4 implemented, including
out-of-process iframes as an embedder opt-in (the frame part of this phase is the
one ADR 0057, still proposed, would move from an opt-in to a browser rule); phase 5
partial. Each phase's status section records what is enforced and what is still
open.
Date: 2026-12-02
Relates to: `docs/security/threat-model.md`, ADR 0009 (M10 usability & security)

## Context

Today the engine is one process and one thread:

- `swiftforge-ffi` (`sf_engine_create`, `sf_page_load_url`, `sf_page_render`, …)
  is thread-confined and drives `swiftforge-page`, which calls
  `swiftforge-net::Fetcher::fetch` **synchronously** from `navigate()`
  (`rust/crates/swiftforge-page/src/navigation.rs`).
- HTML parse, CSS cascade, JS execution (`swiftforge-js`), layout, and software
  rasterization all run in that same address space as the network stack, the
  cookie jar, history, and the AppKit shell's process.
- There is no `Origin` type, no same-origin policy, no CORS, no CSP, no
  permissions, and no storage partitioning. `swiftforge-net` sends no `Origin`
  header and handles no `Access-Control-*` headers; the cookie jar is
  "minimal (name=value, path, expiry)" with no `Secure`/`HttpOnly`/`SameSite`.
- `docs/security/threat-model.md` states the consequence plainly: a malicious
  page can exercise any engine bug in-process, so the browser is "not secure for
  untrusted browsing."

Everything built on top of this — real-site compatibility, network breadth,
performance — inherits the constraint that **untrusted content is executed with
the authority of the whole browser**. This ADR defines the trust boundary, the
policy that boundary enforces, and the profile that tells us when the work is
"done enough".

## Decision

### D1. Target profile — "Safe Web v1"

"Real web engine" is not a finish line; this profile is. Everything in later
phases is justified by it, and features outside it are explicitly deferred.

**In scope (must work, with isolation and policy enforced):**

| Area | Target |
|---|---|
| Documents | Static HTML, SSR output, and CSR apps (React/Preact/TanStack, Vue, Svelte, Lit) that render meaningful content |
| CSS | Block flow, inline text, flexbox, grid, custom properties, `@media`, transitions; selectors: type/class/id/attr/descendant/child/sibling/structural |
| JavaScript | The current interpreter, both async styles, ES modules, a documented built-in set (see `docs/standards/js.md`) |
| Network | HTTP/1.1 GET with redirects, cookies, caching, TLS validation; **all** requests brokered and origin-checked |
| Subresources | Stylesheets, scripts, modules, images, inline SVG |
| Interaction | Pointer + keyboard input, focus, text entry in form controls, scrolling, link/form submission |
| Storage | `localStorage`/`sessionStorage`, partitioned per origin with quotas; cookies with `Secure`/`HttpOnly`/`SameSite` |
| Security | Site isolation, sandboxed renderer, same-origin policy, CORS, CSP (level 2 subset), mixed-content blocking, permission prompts (default deny) |
| Diagnostics | Reproducible crash page, console forwarding, resource-limit reporting |

**Out of scope for v1 (documented, not silently missing):** JIT, tracing GC,
WebAssembly, WebGL/WebGPU, media playback/DRM, WebRTC, Web Notifications,
Service Workers, IndexedDB/Cache API, Workers (until the IPC model is proven),
extensions, multi-account profiles, sync, spellcheck, printing.

**Acceptance criteria — the profile is met when all hold:**

1. **Isolation invariants hold under adversarial fixtures** (`fixtures/security/`,
   added with phase 5):
   a cross-origin iframe's DOM cannot be read or mutated, a page cannot read
   another origin's cookies or storage, a page cannot reach the network or the
   filesystem except through the broker, and inline script blocked by CSP does
   not execute.
2. **Crashes are contained**: killing the renderer reloads the tab; the browser
   process, other tabs, history, and the Swift shell survive.
3. **Resource limits are enforced** per renderer (memory/CPU/node caps) and a
   page that exceeds them is terminated, not allowed to take down the browser.
4. **Breadth**: a curated site corpus (`fixtures/sites/`, to be created and
   reviewed) renders and scrolls without a crash and without a cross-origin
   leak; WPT security/URL/DOM subsets run and report a pass rate (no score
   target in v1; the number must be real). The existing probes — the Croissant
   app (`docs/plans/streaming-hydration.md`), `swiftforge-bench/tests/google.rs`,
   `swiftforge-bench/tests/croissant_render.rs`, and the Speedometer suites —
   are the seed of that corpus.
5. **Fuzzing**: HTML, CSS, JS, and URL targets run under `cargo-fuzz` for a
   documented duration per release with no crashes; findings become regression
   tests.
6. **No claim without a test** (project governance rule): every row in the
   in-scope table is backed by a test in the owning crate or in
   `swiftforge-test-support`, and every gap has a row in `docs/standards/`.

### D2. Process architecture

Three roles, matching the platform's trust levels (not the current crate graph):

```
┌─────────────────────────────────────────────────────────────┐
│ Browser process (privileged)                                │
│  AppKit shell (Swift) ── C ABI ── FFI                       │
│  profile: history, bookmarks, cookies, permissions, cache   │
│  network stack (ureq/rustls)     IPC broker                 │
└───────────────▲─────────────────────────────┬───────────────┘
                │ brokered resources          │ opaque origin
┌───────────────┴─────────────────────────────▼───────────────┐
│ Renderer process (untrusted, sandboxed) — one per site      │
│  HTML → DOM → CSS → JS → layout → display list → raster     │
│  no sockets, no filesystem, no AppKit, no ambient authority │
└─────────────────────────────────────────────────────────────┘
```

- **Browser process** keeps the existing C ABI, so `macos/` remains a thin
  shell. It owns all authority: sockets, TLS, cookie jar, cache, history,
  bookmarks, permission grants, and the sandbox policy.
- **Renderer process** is one per **site** (scheme + registrable domain, see
  D4), reused for same-site navigation. Cross-site iframes get their own
  renderer (out-of-process iframes) — that is what makes cross-origin DOM
  access impossible rather than merely forbidden.
- **GPU process** stays out of scope; rasterization remains in the renderer
  until the Metal backend is designed.

Staging is deliberate and honest:

| Stage | Provides | Does **not** provide |
|---|---|---|
| Process-per-tab | crash containment, renderer restart | security isolation |
| Process-per-site | cross-site isolation | protection from a compromised kernel/UI |
| Sandboxed renderer | no ambient authority | resistance to a browser-process bug |

### D3. IPC

- New crate `swiftforge-ipc` with an explicit, versioned `Message` enum,
  length-prefixed framing, request ids, cancellation, and backpressure.
- Codec: `serde` + `postcard` (compact, no `unsafe`, `no_std`-friendly). The
  alternative — a hand-written codec — is rejected because every wire type
  becomes a parser that must be fuzzed; we get that for free with a
  well-tested codec. This is the only new "platform" dependency and it is
  documented as such (`docs/` dependency table).
- Transports behind a trait so tests run with an **in-process loopback** and
  production uses pipes: the same code paths are exercised in unit tests.
- Frames: pixels go through a shared-memory buffer (double-buffered, with damage
  rects) rather than the message pipe; the pipe carries only control messages
  and resource handles. Copying over the pipe is the fallback when shared
  memory is unavailable.
- Message sketch:
  - Browser → renderer: `LoadDocument{request_id, url, origin, body}`, `Commit`,
    `Resize`, `Input{pointer|key}`, `Resource{request_id, body, status}`,
    `Stop`, `Shutdown`.
  - Renderer → browser: `RequestResource{request_id, url, mode, credentials,
    referrer, destination}`, `NeedPermission{feature, origin}`,
    `Console{level, text}`, `DidCommit{url, history_mode}`,
    `FrameReady{size, damage}`, `LimitExceeded{resource}`.
- If the renderer dies or a message is malformed: discard its state, show a
  crash page, keep everything else alive. No unwinding across the boundary.

### D4. Origin model and policy

Introduce a first-class origin, owned by the browser process and passed to the
renderer with each document:

```rust
enum Origin {
    Tuple { scheme: Scheme, host: Host, port: u16 },  // http/https/ws
    Opaque { nonce: u128 },                           // file:, data:, blob:, sandboxed
}
```

- **Normalization**: lowercase host, drop default ports, IDNA for non-ASCII
  hosts, path normalization before any comparison. Serialization is the only
  form used in headers/logs.
- **Site** = scheme + registrable domain, computed with a public-suffix list
  (start with an exact-host approximation; the PSL is a tracked dependency in
  the same table as above, and until it lands, site isolation is
  **conservative**: more processes, never fewer).
- **Enforced at these boundaries** (each with a test):
  - frame DOM access (`contentDocument`, `contentWindow`, `postMessage`
    `targetOrigin`), cross-origin `window` property access;
  - `fetch`/`XMLHttpRequest`: same-origin reads, CORS simple requests and
    preflight, credential rules, opaque responses for `no-cors`;
  - storage and cookies (per-origin / per-site keys);
  - navigation (`frame-ancestors`, top-level navigation to non-http schemes),
    mixed content (block active, upgrade passive), referrer policy.
- **CSP**: parse and enforce `default-src`, `script-src` (with nonce/hash),
  `style-src`, `img-src`, `connect-src`, `frame-ancestors`, `base-uri`;
  `report-only` supported; violations reported to the browser process. Enforcement
  lives in the renderer; policy input comes from headers/`<meta>` parsed by the
  renderer but validated against the committed origin.
- **Ambient authority**: the renderer gets no sockets and no filesystem. The
  browser process refuses requests whose URL origin is not permitted by the
  document's policy, applies the redirect-hop limit, strips forbidden headers,
  and adds `Origin`/`Referer` itself.

### D5. Cookies, storage, permissions

- **Cookies**: `Secure` (only over TLS), `HttpOnly` (never visible to JS),
  `SameSite=Lax|Strict|None` (default `Lax`, `None` requires `Secure`),
  host-only vs domain scope, per-site partitioning by top-level site, size and
  count caps, and eviction policy. The jar moves behind the broker; the
  renderer only sees a per-request snapshot.
- **Storage**: `localStorage`/`sessionStorage` keyed by origin, backed by the
  browser process with per-origin quotas and eviction; no storage for opaque
  origins.
- **Permissions**: closed set for v1 (camera, microphone, geolocation,
  notifications, clipboard-read). Default deny, prompt shown by the browser
  process (Swift sheet), grant keyed by `(origin, feature)`, remembered grants
  persisted with the profile. Renderer can only *request*; it can never grant.

### D6. Sandbox

- macOS seatbelt profile (`sandbox_init`) applied to the renderer at spawn:
  deny network, deny filesystem writes, allow read-only access to the engine's
  runtime resources (fonts, ICU data if any), allow shared memory and Mach IPC
  only to the browser process.
- Code-signing entitlements updated accordingly; the browser process keeps
  network/file entitlements, the renderer has none.
- Verified with an automated probe (added with phase 4): in the sandboxed
  renderer, `socket`/`connect`/`open` on a temp path must fail.
- App Sandbox (Mac App Store-style) is a later packaging concern; the seatbelt
  profile is the enforcement mechanism now.

### D7. Conformance and fuzzing gates

- Wire `cargo-fuzz` targets for the HTML tokenizer/parser, CSS parser, JS
  parser, URL parser, and the IPC decoder. Gate: N hours clean per release.
- Vendor a WPT subset (URL, DOM, fetch, CSS selectors/cascade) and publish the
  pass rate; no invented numbers.
- Adversarial fixtures run in CI as normal tests: cross-origin reads, cookie
  theft, CSP bypass attempts, sandbox escape probes, IPC fuzz corpus.

### D8. Migration phases

Rough effort assumes one engineer; these are ordering devices, not promises.

| Phase | Work | Exit criterion |
|---|---|---|
| 0 (this ADR) | Design, profile, invariants | Reviewed; open questions closed |
| 1 | `Origin`/`Site` types + normalization; `Origin` header; cookie attributes + partitioning; storage keys per origin | Unit tests for normalization/policy; existing render probes (Croissant, Google, Speedometer) unchanged |
| 2 | `swiftforge-ipc` crate with in-process transport; move fetch behind a broker trait; renderer request/response for subresources | Same behaviour as today through the broker path; IPC decoder fuzz target |
| 3 | Process-per-tab split (renderer binary, pipes, shared-memory frames, crash page) | Killing the renderer reloads the tab; shell unchanged |
| 4 | Process-per-site + out-of-process iframes; seatbelt sandbox; sandbox probe test | Isolation invariants 1 and 2 in D1 pass |
| 5 | CORS, CSP, mixed content, permissions, quotas, per-renderer limits | Invariant 3 and the security rows of the profile pass |
| 6 | WPT subsets, fuzzing gates, curated site corpus, documentation refresh | Acceptance criteria 4–6 hold; docs matrices re-measured |

Dependencies that must not be skipped: D4 (policy) is only trustworthy once D2
(isolation) exists, and D2 is only useful with D6 (sandbox). Doing them in the
reverse order produces a false sense of safety.

## Consequences

- **Performance**: IPC adds latency per resource and per frame; synchronous
  `Fetcher::fetch` inside `navigate()` cannot survive the split — navigation
  becomes a state machine in the browser process with the renderer reporting
  `DidCommit`. This is a real refactor of `swiftforge-page::navigation`.
- **Complexity**: two process roles, a wire protocol, and crash recovery. Tests
  must run against both transports; `MockFetcher` remains the offline path.
- **Platform coupling**: `sandbox_init`, shared memory, and process spawning are
  macOS-specific; they go behind a `swiftforge-platform` seam so Linux is
  possible later without touching the engine.
- **Dependencies**: `serde` + `postcard` and a public-suffix list are added
  deliberately and documented; the "no browser engine" rule is unaffected.
- **Security is now testable**: every claim in the threat model becomes an
  executable fixture, which is the main reason to do this before adding
  features.

## Phase 1 status (implemented 2026-12-02)

Landed, each with tests:

- **`swiftforge-origin`** (new crate): `Origin`/`Scheme`/`Site`,
  normalization (lowercase host, default ports dropped, trailing dot removed,
  IDN via the `url` crate, IPv6 literals), opaque origins for non-network
  schemes, `is_same_origin`/`is_same_site` (conservative: exact host), opaque-safe
  identity keys, and `referrer_for` (a `strict-origin-when-cross-origin` subset).
- **`swiftforge-net`**: `FetchRequest` with `Origin`/`Referer` computed by the
  engine, `Fetcher::fetch_request` (default method, overridden by
  `UreqFetcher`), and a rewritten `CookieJar`: `Secure`, `HttpOnly`, `SameSite`,
  host-only vs `Domain` (bare-TLD/foreign domains rejected), `Path` scoping,
  `Max-Age` expiry and deletion, per-top-level-site partitioning, and separate
  network (`Cookie` header) and script (`document.cookie`) views.
- **`swiftforge-webapi`**: `WebState::document_origin` maintained with the page
  URL; Web Storage keyed by origin (local/session separate, opaque origins not
  shared and not persisted); the `fetch` global uses the host's fetcher when one
  is installed and sends engine-supplied `Origin`/`Referer`.

Deliberately still open (tracked here, not claimed as done):

- The document/subresource loader in `swiftforge-page` still calls
  `Fetcher::fetch` directly: it sends no identity headers, never consults the
  cookie jar, and stores no `Set-Cookie`. That belongs to the broker (phase 2),
  where the browser process owns the jar.
- No CORS/SOP enforcement, CSP, permissions, or storage quotas — phase 5.
- `Expires` date parsing and the public-suffix list remain documented gaps in
  `rust/crates/swiftforge-net/src/cookies.rs`; site isolation stays exact-host
  (over-isolating) until the PSL lands.

## Phase 2 status (implemented 2026-12-02)

- **`swiftforge-ipc`** (new crate): the browser ↔ renderer `Message` protocol
  (document load/navigate/commit, resize, input, resource request/answer/failure,
  cookies, permissions, console, frame-ready, limits), direction validation so
  neither side can send the other's verbs, and serde + postcard framing with a
  `u32` length prefix, a 16 MiB cap enforced *before* allocation, and truncation
  checks. `FrameReader`/`FrameWriter` carry streams; `pair()` is the in-process
  transport. Tests cover every message, framing and oversize/truncation errors,
  direction enforcement, close semantics, and a deterministic random-byte pass
  (cargo-fuzz needs nightly; the invariant tested is "errors, never a panic").
- **`swiftforge-net::FetcherBroker`**: the renderer never speaks HTTP itself.
  The broker owns the `CookieJar`, derives `Origin`/`Referer` from the current
  document (`strict-origin-when-cross-origin` subset), attaches `Cookie`, stores
  `Set-Cookie`, and gates both directions with
  `Credentials::{Include, Omit, SameOrigin}`. Only `http`, `https` and `file`
  requests pass; partitioned cookies stay scoped to their top-level site. It
  implements `Fetcher`, so a loader joins the broker path by being wrapped once.
- **`swiftforge-page::navigate`** wraps its fetcher in a broker per navigation:
  the document fetch, stylesheets, scripts, modules, source maps and images all
  travel the broker path, and the JS `fetch` / dynamic-import path shares the
  same jar and identity rules through `set_fetcher`.

Known issue surfaced while verifying phase 2 (pre-existing, unrelated to the
broker): `swiftforge_js` guards recursion with `MAX_DEPTH = 256`, but in
unoptimized builds 256 interpreter frames need more native stack than a test thread has, so `js_recursion_is_bounded` sometimes died with a stack
overflow instead of returning the RangeError. **Fixed in phase 3** by budgeting
native stack in the guard — see the phase-3 status below.

Still open (phase 3):

- Broker and renderer are still one process and one object graph: no OS pipe, no
  sandbox, no per-site renderer. The protocol is exercised by `swiftforge-ipc`
  tests, not yet by the shell.
- The jar lives one navigation, so sessions do not survive a page load; the
  browser process gets the single long-lived jar in phase 3.
- No CORS/SOP enforcement, storage quotas, or permission prompts (phase 5).

## Phase 3 status (in progress, 2026-12-02)

Landed so far:

- **JS call guard now budgets native stack**, not just depth
  (`swiftforge-js/src/runtime/stack.rs`). On macOS it reads the thread's real
  stack bounds (`pthread_get_stackaddr_np`/`pthread_get_stacksize_np`) and
  refuses a call once the frame would come within 1 MiB of the bottom; other
  platforms fall back to a fixed budget. Measurement that motivated it: a
  debug-build call frame costs roughly 35 KB, so 256 frames need ~9 MB — more
  than the 8 MiB main thread and far more than a 2 MiB test thread. Tests set
  `RUST_MIN_STACK = 32 MiB` in `.cargo/config.toml` so the suite exercises the
  same depth the app has. `js_recursion_is_bounded` is now deterministic
  (3/3 runs) instead of intermittently aborting.
- **`swiftforge-ipc::PipeTransport`**: OS-handle transport with a framing
  reader thread, direction validation, and `Disconnected` after the frames
  already written are delivered. Tested over a real `socketpair`, including the
  crash case (peer end shut down → queued frame delivered → `Disconnected`).

- **`swiftforge-browser`** (new crate): `Session` owns one renderer process —
  spawns it, sets its viewport, hands it documents the browser already fetched,
  collects `Frame`/`DidCommit`/`Console`, and turns a dead pipe or exited child
  into `SessionState::Crashed(reason)`. `reload()` spawns a fresh renderer and
  re-sends the last document, which is what a crash page's Reload button does.
- **`swiftforge-renderer`** (new crate + `swiftforge-renderer` binary): serves
  the protocol on stdin/stdout, renders `LoadDocument` with the existing engine
  (`InteractivePage`), and replies `DidCommit` + `FrameReady` + `Frame`
  (RGBA8 plus text runs). Frames above half the IPC frame cap report
  `LimitExceeded` instead of trying to send, and are the reason phase 3b needs
  shared memory.
- **Subresources come from the browser** (3c core): after a document lands the
  renderer lists its stylesheets and images (`renderer/src/resources.rs`),
  sends `RequestResource` for each, applies the answers (author CSS, image
  cache) and only then renders. `Session::set_resource_handler` is the browser
  side: the handler owns the network and policy (a `FetcherBroker` in the real
  browser; a closure in tests). Evidence:
  `subresources_come_from_the_browser` — a page whose only green comes from
  the browser-supplied stylesheet paints green, and both the stylesheet and the
  image URL were requested. Classic scripts are deliberately **not** requested
  yet: fetching without executing (or executing without a brokered network)
  would be worse than the gap.

Evidence (`swiftforge-renderer/tests/process.rs`, driving the real binary):

- `renders_in_a_separate_process` — different PID, 200×150 RGBA frame, the
  document's `background-color` actually painted, `DidCommit` reported.
- `killing_the_renderer_is_contained_and_reload_recovers` — after `kill()` the
  session reports `Crashed`, `reload()` starts a new PID and renders the same
  document again.
- `viewport_resize_reaches_the_renderer` — `Resize` produces a frame at the new
  size.

- **Queries round-trip over the protocol** (prerequisite for the FFI swap): the
  shell's synchronous reads (`sf_page_eval`, `eval_number`, `eval_string`,
  `sf_page_click`, `scroll_y`, `content_height`, `has_animations`,
  `node_count`, `display_items`, `set_scroll`, `render`, dispatch) are
  `Message::Query { request_id, kind }` answered with `QueryResult` /
  `QueryFailed`. `Session::query(kind, timeout)` blocks, keeps any frames that
  arrive meanwhile, and returns `Timeout` or a crash error instead of hanging;
  queries that can repaint (eval, click with a DOM change, scroll, dispatch,
  render) send a fresh `Frame` right after the answer. Evidence:
  `queries_round_trip_to_the_renderer` (eval number/string, node count,
  animation flag, content height, scroll→scroll_y, click→resolved link URL,
  script error→error) and `queries_fail_when_the_renderer_is_gone`.

- **Classic scripts run in the renderer**: `InteractivePage::scripts()` lists
  classic `<script>` elements in document order (inline bodies locally,
  `src` resolved), the renderer requests external bodies like any other
  subresource (`ResourceKind::Script`), and `run_scripts()` executes them in
  order with `document.currentScript` set, reporting failures as console
  messages without stopping later scripts. Evidence: `scripts_run_in_the_renderer`
  (external body supplied by
  the browser sets the background and a counter, the inline script that follows
  increments it — `window.n == 2` — and the page paints green) and
  `collects_classic_scripts_and_skips_modules`.
- **Script `fetch` is brokered** (3c for scripts): the renderer's connection
  (`Link`) is shared with the page's fetcher, so a `fetch` inside a running
  script becomes `RequestResource` and blocks for the browser's answer with the
  message loop's own reader; messages it reads that it was not waiting for are
  deferred back to the loop, not dropped. Identity stays on the privileged side:
  only the referrer travels, the browser derives `Origin` and attaches cookies.
  With no link the page gets a `NoNetwork` fetcher instead — fail closed, never
  a local HTTP client. Evidence: `script_fetch_goes_through_the_browser` (page
  script `fetch('/data.txt')` reaches the browser's handler, the promise chain
  resolves with the browser-supplied body, and the renderer logs no errors).
  This also fixed a real defect: the renderer built pages without setting their
  URL, so `document.URL`, `location.href` and every relative `fetch` resolved
  against nothing; `set_page_url` is now applied on load and on rebuild.
- **Module scripts run out of process** with a brokered import graph:
  `InteractivePage::run_module_scripts` collects `<script type="module">`
  (external and inline), and `load_module_graph` walks the imports through the
  page's fetcher — the browser — registering each module and its source map.
  An entry that is already registered (an inline module) is never fetched, so a
  synthetic `#inline-module-N` URL cannot leak onto the wire. Evidence:
  `module_scripts_load_through_the_browser` — an entry module importing
  `./dep.mjs` has both URLs requested from the browser, the imported module runs
  (`window.dep == 'yes'`), the entry runs (`window.m == 'ok'`), and no errors are
  logged. Dynamic `import()` remains a *parser* gap, not a transport one: the JS
  parser rejects `import(...)` as an expression (`expected import binding`) in
  both classic and module scripts, so it cannot be brokered yet; the graph
  loader does pre-scan such call sites textually, which is harmless but does not
  make them run.

- **The C ABI drives the renderer**: production always renders out of process;
  `SFPage` holds a `RemotePage`, and every shell call
  (`load`, `render`, `eval*`, `click`, `scroll*`, `node_count`, `dispatch`,
  `copy_pixels`, `text_runs_json`, resize) is dispatched to whichever is
  present. The host side owns the network: documents are fetched through a
  `FetcherBroker` here, and the renderer's subresource/`fetch`/module requests
  come back to it as `RequestResource`. Frames and glyph runs arrive as
  protocol messages and are copied out through the same C functions as before,
  so the Swift shell is unchanged. `sf_page_is_remote` reports which engine is
  live. A renderer that cannot start leaves the page without an engine: every
  load fails with `renderer unavailable: …`, so the document never runs in the
  shell process. Only a debug/test host may opt into `InteractivePage` with
  `SF_RENDERER=in-process` through the test-only allowance; a production binary
  never enables it and refuses the escape. Evidence: `c_abi_runs_on_the_renderer_process` — through the C ABI only, a
  file page's inline script paints green in the renderer and those pixels come
  back via `sf_page_copy_pixels`, `sf_page_eval_number` returns `8`,
  `sf_page_eval_string` returns `"7"`, `sf_page_node_count > 3`, and
  `sf_page_is_remote` is true. The same test run with `SF_RENDERER_BIN` set to
  the copy inside `SwiftForge.app/Contents/Resources` also passes, so the
  packaged (release) renderer is not just present but functional.
  `a_missing_renderer_fails_the_load_instead_of_running_the_document_here`
  points the renderer at a non-executable file: the load fails, the error names
  the missing renderer, and the page keeps zero nodes and zero display items.
- **The renderer ships in the bundle**: `scripts/build-app.sh` builds
  `swiftforge-renderer` for the host triple, copies it to
  `SwiftForge.app/Contents/Resources`, and re-signs ad-hoc (adding a file
  invalidates the app's signature). `--run` executes the bundle binary directly
  when a test override is set, because `open` does not forward the environment.
- **A crash during load is contained**: the remote backend respawns the
  renderer once and retries the document. The reload path itself is covered by
  `killing_the_renderer_is_contained_and_reload_recovers`; the FFI-level crash
  retry is *not* exercised by a test, because the C ABI exposes no way to kill
  the child.

- **Per-frame state travels with the frame**: the renderer sends
  `Message::FrameState` (scroll offset, content height, animation flag, node and
  display-item counts) immediately before the frame it describes, and the
  browser caches it. `Session::scroll_y()`, `content_height()`,
  `has_animations()`, `node_count()` and `display_items()` read that cache, so
  the shell's per-frame polling costs no pipe round-trip; the remote backend
  uses them, and repainting calls (`SetScroll`, `Render`, `Eval`, dispatch)
  wait for the frame that carries the new state before returning. Evidence:
  `frame_state_arrives_with_every_frame` (state present after load for a
  2000 px page, and the cached offset follows a scroll) and the C-ABI test's
  `sf_page_set_scroll(120)` → `sf_page_scroll_y() == 120`. Getting that test
  right also showed the clamp works: a page shorter than the viewport scrolls to
  0, which is why the test page is 2000 px tall.

- **Frames travel through shared memory (3b)**: the renderer creates a POSIX
  shared-memory region sized to its canvas (`swiftforge-ipc::shm`, `libc` on
  unix), announces it once with `FrameBufferReady`, then writes each frame into
  it and sends `FrameShared` — which carries only dimensions and glyph runs, no
  pixels. The browser maps the region once and copies into its own buffer for
  the host. The mechanism is behind `ServeOptions { shared_frames }`
  (`--no-shared-frames` on the renderer binary): if a region cannot be created
  or mapped, the renderer falls back to copied `Frame` messages rather than
  painting nothing, and does not retry sharing for that connection. Evidence:
  `create_then_open_sees_the_same_bytes` (the region really is shared between
  two mappings), `frames_travel_through_shared_memory` (the shell-side frame is
  flagged as shared and still shows the page's red box) and
  `copied_frames_still_work_when_sharing_is_off` (the fallback path delivers the
  same pixels). Not measured: the speedup. The 4 MB pipe payload per paint is
  gone by construction (`FrameShared` has no pixel field), but no benchmark was
  run, so no number is claimed.

- **Damage comes from the display list, not from comparing pixels (3b)**: the
  renderer keeps the display list its shared buffer holds and diffs the next
  one against it (`list_damage`). Two identical lists rasterize to identical
  pixels, so an unchanged repaint damages nothing and copies nothing; a changed
  item contributes the bounding box of its paint op in both lists, so a box
  that only changed colour ships that box rather than the frame. Overlapping
  and touching rects are merged, up to 32 rects are shipped separately, and a
  larger or mostly-covered damage collapses to one full frame. Text runs are
  deliberately excluded: `render_without_text` paints no glyph pixels, the host
  shapes them from `FrameShared`'s runs, so a text-only change is zero pixel
  damage with fresh runs. Evidence: `identical_lists_damage_nothing`,
  `a_changed_box_is_reported_tightly`, `far_apart_changes_stay_separate`,
  `a_new_list_damages_everything`, `text_changes_paint_nothing` and
  `shared_buffer_copies_the_rects_it_advertises` (unit), plus
  `an_unchanged_repaint_damages_nothing`, `damage_only_covers_the_changed_area`
  and `damage_keeps_far_apart_changes_separate` against a real renderer (two
  20x20 boxes 130 px apart report two rects covering 800 px of 30000, and the
  patched frame really shows both new colours). Not measured: the speedup. The
  bytes are provably fewer (an unchanged repaint copies nothing), but no
  benchmark was run, so no number is claimed.

- **`Session::pump` now returns only a frame it actually received**: it
  previously handed back the cached frame as soon as any message (such as
  `FrameState`) was handled, which could report the previous paint as the
  result of a repaint. A frame counter makes "new pixels" explicit.

- **Scrolling is a shift, not a repaint (3b)**: `SetScroll` used to answer
  "repaint" and go through `render()`, throwing away the fast re-rasterize
  `InteractivePage::scroll_to` had just done (~1.5 ms of a ~35 ms full render).
  The query now marks `scroll_repaint` and the serve loop ships
  `frame_messages()` instead, which only reads the canvas the page already
  produced — no cascade, no layout, no rebuild of the display list. The damage
  for a translated list is not a full frame either: `list_damage` recognises
  "the same list moved by one dy" (`translated_damage`) and reports the band
  that scrolled into view, carrying the offset in `FrameShared.shift` so the
  browser can move its own pixels (`shift_rows`) before restamping that band.
  Evidence: `a_translated_list_damages_the_exposed_band` (unit: 40 px scroll →
  band `{y:110,h:40}`, shift −40) and
  `scrolling_damages_the_newly_exposed_band` (real renderer: one 200x40 band at
  the bottom, `scroll_y` 40, and the shifted frame really shows the red box cut
  off after 20 rows with white below). Not benchmarked; what changed is
  structural (one call site no longer calls `page.render()`).
- **List damage diffs head and tail, not indices (3b)**: before comparing, the
  unchanged prefix and suffix are trimmed, so an inserted or removed item
  damages itself rather than everything after it. Evidence:
  `an_inserted_item_only_damages_itself` (inserting one 10x10 box in the middle
  of a four-item list damages exactly that box).

Still open in phase 3: the remote backend has only been exercised through tests,
not through a full app session. Dynamic `import()` needs parser support before
it can be brokered. Damage is still derived by comparing whole display lists
rather than from per-node dirty flags out of the cascade and layout, so a change
that leaves every item equal but moves many of them (a reflow above the
viewport) damages each moved item and usually collapses to a full frame. Page
scripts do run in the renderer and their network is brokered; what the renderer
itself must not be able to do (open a socket) is the sandbox's job (phase 4),
and `tests/sandbox.rs` asserts it.

Two gaps surfaced while testing the renderer, both fixed with tests:

- **Text never left the renderer.** The engine's canvas is produced by
  `render_without_text`; the AppKit shell paints glyphs from
  `sf_page_text_runs_json`. `Message::Frame` now carries `text_runs`
  (`swiftforge_ipc::TextRun`: x, baseline, size, colour, text), so an
  out-of-process page has words. `swiftforge-renderer/tests/process.rs::
  text_runs_reach_the_browser` asserts the runs arrive with the styled size and
  colour.
- **`background: #ff0000` painted nothing** (while `background-color` worked):
  the shorthand is stored as a colour, and `resolve_background` bailed out
  before looking at the colour form. It now tries the colour value first and
  then scans the token list, so `url(x.png) no-repeat #fff` also yields white.
  Regression tests in `swiftforge-page/tests/background_shorthand.rs`;
  `docs/standards/css.md` marks the shorthand supported again.

## Phase 4 status (partial, 2026-12-02)

The renderer is now confined by the OS, not only by the protocol.

- **Seatbelt profile** (`swiftforge_renderer::sandbox`): `(deny default)` — an
  allowlist, not a denylist — with the few capabilities the renderer actually
  needs: two Mach services (`com.apple.system.notification_center`,
  `com.apple.system.logger`), POSIX shared memory (frames, in all four
  `ipc-posix-shm*` flavours), read access to `/usr/lib`, `/usr/local/lib`,
  `/System/Library`, `/Library/Apple/System`, `/dev/urandom`, `/dev/random`,
  `/dev/null`, write to `/dev/null`, `sysctl-read`, and signalling itself. No
  network, no file writes, no other reads, no other Mach lookups. Applied with
  `sandbox_init` in `serve_stdio_with` *before the first message is read*. This
  is D6's "deny network, deny filesystem writes, allow read-only access to the
  engine's runtime resources", tightened to the point where the profile is the
  complete inventory of what the engine is allowed to do. Neither read denial
  nor Mach-narrowing costs anything: page content arrives over the IPC pipe, the
  engine crates contain no `fs::read`/`File::open`, the DOM exposes no
  filesystem API, and the renderer talks to the browser over inherited pipes,
  not through the bootstrap namespace.
- **Fail-closed**: `sandbox::confine` is the only door in. If the profile cannot
  be applied — rejected profile, or a platform with no sandbox implementation —
  the renderer exits instead of serving pages unsandboxed. `--no-sandbox` is an
  explicit, test-only escape hatch. (This replaces the earlier behaviour where a
  non-macOS renderer printed "not sandboxed" and served anyway.)
- **Evidence** — `the_renderer_cannot_reach_the_network_or_write_files` runs the
  real binary with `--sandbox-check`, which applies the profile and then reports
  what it may do: `tcp-connect=denied`, `file-read=denied`,
  `file-write=denied`, `mach-lookup=denied`, `shared-memory=allowed`,
  `runtime-read=allowed`. Two of those are deliberately paired against a
  baseline so they cannot pass vacuously: `mach-lookup-before=found` records
  that the probed service (`com.apple.system.DirectoryService.libinfo_v1`)
  exists *before* confinement, so the later `denied` is the sandbox rather than
  a missing service; `runtime-read=allowed` shows the read allowlist is neither
  empty nor too tight for the process to run. Shared memory stays allowed
  because frames travel through it. Every other test in
  `swiftforge-renderer/tests/process.rs` spawns the renderer with no extra
  flags, so the whole renderer suite (documents, subresources, scripts,
  brokered `fetch`, modules, shared-memory frames, damage, scrolling, queries)
  now runs inside the sandbox — a brokered `fetch` working while `socket()` is
  denied is the point of phase 3c plus phase 4 together.
- **Shared-memory objects are identified, not guessed (3b hardening)**: the
  browser issues a per-session token in `Message::Attach` (over the pipe, never
  argv or the environment), and the renderer must name its buffers
  `/sf-<token>-<target>-<counter>` (the target was added when one process began
  hosting several tabs). The browser maps only a name that matches its own
  token *exactly* — another session's buffer, a foreign name, or a malformed one
  is ignored with a console error instead of being mapped. A renderer that never
  received a token sends copied frames rather than creating an object nobody can
  attribute. Reads of the object are mapped read-only (`PROT_READ`, `O_RDONLY`),
  so the browser cannot corrupt a renderer's buffer, and `open` requires the
  object to be at least the announced size (`fstat`) because mapping past its
  end would `SIGBUS` on first touch. Evidence:
  `only_this_sessions_buffers_are_accepted`,
  `shared_buffers_are_named_with_the_attached_token` (also asserts the name
  fits Darwin's 31-character `PSHMNAMLEN`),
  `frames_are_copied_without_a_session_token`, `only_the_creator_can_write` and
  `a_region_that_is_too_small_does_not_open`. The token is 64 bits, not 128,
  purely because of that 31-character name limit; the residual risk is a
  same-user process guessing a live name and mapping that frame, which it could
  already do by reading the browser's memory if it could read it at all.
- **Process-per-site, shared by every tab of the site**: a renderer process is
  bound to the site (`eTLD+1` via `swiftforge_origin::Site`) it was started for,
  and every tab of that site lives in the same process as a *target* — a
  document inside the process with its own page, counters and frame buffer.
  The first tab of a site spawns the process; later tabs join it. A navigation
  to a different site releases this tab's target and joins (or starts) the
  process for the new site; the old process keeps the tabs still on its site
  and is shut down when its last target closes. Messages about a target travel
  inside `Message::ToTarget` / `Message::FromTarget`, and the renderer rejects a
  malformed envelope (a wrapped verb the other side may not send, or nesting),
  so a frame, query answer or resource reply cannot be handed to the wrong tab
  (`a_renderer_rejects_an_envelope_it_may_not_receive`).
  Shared-memory names gained the target
  (`/sf-<token>-<target>-<counter>`) so two documents in one process cannot
  announce the same buffer, and a session maps only its own. Closing a tab
  (`Session::close`, what the shell's page teardown calls) frees that document;
  only `Session::kill` takes the whole process down. Evidence:
  `two_tabs_of_one_site_share_a_renderer_process` (same pid, the joined tab's
  own document painted and committed, both tabs answer queries),
  `closing_one_tab_keeps_the_shared_process_for_the_other` (the surviving tab
  keeps the pid and still answers), `tabs_of_different_sites_get_different_processes`,
  `a_cross_site_navigation_starts_a_new_renderer`,
  `a_same_site_navigation_keeps_the_renderer`, and the unit test
  `only_this_sessions_buffers_are_accepted` (which now also rejects a buffer
  from another target of the same session).
- **A killed renderer shows a crash page, and reload brings the page back**
  (this closes phase 3's exit criterion, "killing the renderer reloads the
  tab"): when the child exits or the pipe closes, `Session` starts a fresh
  renderer for the same site and loads a stand-in document at the original URL —
  a red banner, the URL, and "This page stopped responding". `reload()` then
  starts another renderer and re-loads the real document. Recovery is not
  attempted from the crash page itself, so a renderer that dies repeatedly
  cannot loop; if the replacement cannot be spawned the session stays `Crashed`
  and the failure is visible instead of hiding behind a blank frame. Evidence:
  `a_killed_renderer_shows_a_crash_page_and_reload_brings_the_page_back` (kills
  the renderer with `SIGKILL`, asserts a new pid, a painted banner and the
  original URL, then reloads and asserts the real page is painted again). The
  FFI backend dropped its own reload-once retry: recovery now happens one layer
  down, in the session, and double-recovering only churned processes.
- **Bug found by that work**: loading a document did not clear the renderer's
  remembered display list, so under shared-memory frames a reload diffed the new
  page against the old document's list, concluded "nothing changed", patched
  nothing and showed a blank frame. `Renderer::handle(LoadDocument)` now clears
  `painted`, so a new document repaints in full. The same-site test above is the
  regression test (it failed before the fix).
- **The packaged processes are signed with different entitlements**:
  `macos/SwiftForge.entitlements` gives the browser process the network (and
  user-driven file access); `macos/SwiftForgeRenderer.entitlements` is
  deliberately empty, and `scripts/build-app.sh` signs the bundled renderer
  with it and prints both entitlement sets. This matters for any future
  hardened-runtime or distribution signature: the renderer must not inherit the
  browser's authority. Today the enforcement is still the seatbelt profile —
  entitlements only declare intent until the app is hardened/App-Sandboxed —
  so this is a least-privilege declaration, not a new enforcement mechanism.
  Verified by `codesign -d --entitlements -` on the built bundle (renderer
  `<dict></dict>`, browser with `com.apple.security.network.client`); the
  bundled renderer still passes `c_abi_runs_on_the_renderer_process`.
- **A platform without a sandbox fails closed**: `sandbox::confine` is now the
  single decision point. If confinement was not requested to be skipped and the
  platform cannot confine (or the profile is rejected), the renderer exits with
  an explanation instead of serving unconfined. `--no-sandbox` is the only way
  past it, and it is documented as a test/debug flag. The policy is a pure
  function so it can be tested without confining the test process; evidence:
  `confinement_fails_closed_and_the_override_is_explicit`. This replaces the
  previous behaviour where a non-macOS renderer printed "not sandboxed" and
  served anyway. Non-macOS confinement itself is still unimplemented: the
  renderer refuses to run there rather than pretending.
- **In-process iframes render** — the prerequisite for isolating them. An
  `<iframe>` is now a replaced box (`BoxKind::Frame`) with the HTML default
  300x150 unless `width`/`height` attributes or CSS set another size. Its
  nested document is a real page: own DOM, own JS context, own viewport equal to
  the box (so content is clipped by construction), loaded through the page's
  fetcher — in the renderer that is the browser, so the frame document, its
  stylesheets and its scripts are brokered — or from `srcdoc` with no fetch.
  Frame scripts (inline and external) run; a frame script error does not stop
  the parent. The nested canvas is composited where the frame sits in paint
  order (`build_display_list_with`), not appended at the end, so positioned
  content after the frame still paints above it. Limits: at most 16 frames per
  page and 4 levels of nesting, so a page that embeds itself (directly or
  through a cycle) terminates. Evidence:
  `a_frame_document_paints_inside_its_box` (green only inside the box, white
  outside and below), `an_iframe_without_size_uses_the_html_default_300x150`,
  `a_frame_document_is_fetched_through_the_page_fetcher`,
  `a_frame_runs_its_own_scripts`,
  `a_frame_document_is_fetched_once_not_on_every_render`,
  `a_frame_that_cannot_be_fetched_leaves_the_box_blank`,
  `a_frame_that_embeds_itself_stops_at_the_depth_limit`, and through the real
  renderer `an_iframe_document_is_fetched_through_the_browser_and_painted` (the
  browser's handler supplies the frame document; it paints 100x60 green and
  nothing below the box).
- **Frames repaint and take input.** A frame is repainted when its box is
  resized or when its document changed — noticed by a DOM fingerprint compared
  on each parent paint, so a static frame costs nothing — and a change inside a
  frame counts as a change to the page (its fingerprint is folded into the
  parent's), so a click that only touched the frame still repaints. A click in
  the frame's box is hit-tested in the frame document at frame-local
  coordinates, runs the frame's handlers, and a link there navigates **the
  frame** (fetched through the page fetcher) rather than the top document.
  Evidence: `a_frame_repaints_when_its_document_changes`,
  `a_click_inside_a_frame_is_delivered_to_the_frame`,
  `a_link_inside_a_frame_navigates_the_frame_not_the_top_document`, and through
  the real renderer `a_click_inside_a_frame_repaints_through_the_renderer` (the
  click returns no top-level URL, and the frame's green arrives in the shell's
  next frame).
- **Still absent for frames:** no scroll wheel, focus or keyboard inside a
  frame; no `location`-driven navigation from frame script (only followed links);
  a frame whose script changes on a timer repaints only on the next parent
  paint, because there is no per-frame frame clock; and the script-level
  `contentDocument`/`contentWindow` model in `swiftforge-webapi` is still a
  separate same-process `Document`, not this nested page.
- **Out-of-process iframes exist, and are opt-in.** With a frame loader
  installed by the embedder (`Session::set_frame_loader`, which also turns
  isolation on for that document), the renderer receives
  `SetFrameIsolation { enabled: true }`; its pages then refuse to fetch or
  render a frame from another site and report the frame's box through
  `FrameBoxes` instead (node, absolute URL, viewport box). The browser matches
  each box to a child `Session`: its own renderer for that site (joining the
  site's process when one is already up, through the same `SITE_HOSTS`
  registry), a viewport equal to the box, and the parent's resource broker. The
  parent session pumps its children and composites each child's pixels — and
  its glyph runs, offset by the box — over its own pixels, so the shell keeps
  reading one frame. A box that moves (parent scroll) is a new offset only; a
  new URL or size replaces the child; a box that disappears closes it.
  Isolation is capped at 8 child frames and 3 levels of nesting. Evidence:
  `a_cross_site_frame_runs_in_its_own_process_and_is_composited` (the browser,
  not the parent, loads the frame document; the child pid differs from the
  parent's; green inside the box, white below it),
  `a_cross_site_frame_follows_the_parent_scroll` (the box follows a scroll
  without restarting the child), `a_cross_site_frame_is_reported_and_not_rendered_here`
  and `a_srcdoc_frame_stays_here_even_when_isolation_is_on` (page-level
  policy), and the existing same-site iframe test, which now also asserts that
  no child process was created.
  The shell installs that loader. `Page.setFrameIsolation(true)`, i.e.
  `sf_page_set_frame_isolation`, makes the browser fetch each cross-site frame
  document itself (same broker as any document: cookies, redirects, final URL)
  and composite it from the frame site's process; a load then waits — bounded
  at 250 ms — for those frames to paint, so the first frame the shell shows has
  no holes and a frame that never paints cannot hold the tab back. The C ABI
  stays additive: a debug/test host can select the in-process engine with
  `SF_RENDERER=in-process`; frame isolation then reports `SF_ERR_UNIMPLEMENTED`,
  and that engine keeps rendering frames itself exactly as before. Evidence
  through the C ABI:
  `c_abi_isolates_cross_site_frames` (a page on `127.0.0.1` embedding
  `localhost` paints the frame's green inside its box and white below it,
  `sf_page_child_frames` reports exactly one child process, and the same page
  loaded without the call reports none, which is what keeps isolation opt-in).
  Wiring the shell also exposed a real bug: the renderer's brokered fetcher sent
  its `RequestResource` unscoped, so the second document of a site's process
  (target != 0) waited forever for an answer the browser had queued for the
  first. Requests and replies now carry the document's target
  (`BrokeredFetch::new(link, target)`), and the control page in that test is
  exactly that case.
  **Input follows the boxes.** A click is hit-tested by the browser against the
  boxes it composited (already adjusted for the parent's scroll) before the
  parent's renderer is asked anything: a point inside an isolated frame is
  delivered to that child at frame-local coordinates, and a link the frame
  follows is fetched by the browser and loaded into the **same** child. The
  child remembers the parent's `src` separately from its current document, so a
  frame that navigated is not restarted by the parent's next report of the same
  box. Evidence: `a_click_inside_an_isolated_frame_navigates_the_frame` (the
  click answers `Null`, so the tab does not navigate; the frame's red document
  replaces its green in the same box, white below it; one child frame remains;
  the tab's committed URL is unchanged; and the browser loaded both frame
  documents).
  **Script navigation of an isolated frame.** `location.assign`, `replace`,
  `reload` and the `location.href = …` assignment do not load anything
  themselves: they record the requested URL on
  the page, the renderer emits `NavigationRequested { url }`, and the browser
  resolves and fetches it through its frame loader and loads it into the **same**
  child session — so the frame keeps its box and its process (or moves to the
  process of the site it navigates to, like any document). The assignment form
  is a property write on a host object, so the context now recognises its own
  `location` object and turns `href` into the same request (resolved against the
  document's URL, and readable back at once, as a browser does), while an `href`
  on any other object stays a plain property. That surfaced a second
  interpreter bug: a host property write left the member-read inline cache
  intact, so `location.href = x; location.href` answered the old URL; a host
  write now invalidates the cache. A tab asking to
  navigate itself is reported in the console instead of silently ignored: the
  embedder owns top-level navigation. Evidence:
  `a_frame_that_navigates_itself_is_loaded_by_the_browser` (a frame whose script
  calls `location.assign('/next.html')` ends up showing the red document in the
  same box, one child frame, both frame documents loaded by the browser, and the
  tab's committed URL unchanged) and
  `a_frame_navigates_itself_by_assigning_location_href` (the same document,
  reached through `location.href = '/next.html'`); at page level,
  `a_script_assignment_to_location_asks_for_a_navigation` and at the context
  level `assigning_location_href_asks_to_navigate` plus
  `an_href_on_another_object_is_just_a_property`.
  **The wheel belongs to the frame under it.** Before scrolling the page, the
  shell asks the engine which frame owns the point (`sf_page_scroll_child`,
  i.e. `Session::scroll_child_at`). A point inside an isolated frame scrolls
  that frame's own document — clamped to its content, with the box as its
  viewport — and the composite is rebuilt from the frame's new pixels while the
  page stays where it was. A point outside the boxes, or a frame already at an
  end, answers false and the page scrolls exactly as before. Evidence:
  `a_wheel_over_an_isolated_frame_scrolls_the_frame` (60 px of wheel brings the
  frame's blue band into its box; the page below the box does not move and its
  scroll offset stays 0; outside the box the call declines).
  **A key follows focus, and focus follows the click.** The shell now has a
  keyboard: `sf_page_key(page, key)` (= `Session::key`) carries one key — the
  literal characters for printable input, or a name such as `Backspace`,
  `Enter`, `Escape`, `ArrowLeft` — to the **focused** element. A click sets that
  focus the way a browser approximates it: a form control or a link takes it,
  anything else clears it. A text control that takes a key edits its own value
  (a character is inserted, `Backspace` deletes one) and fires `keydown` first,
  then `input`; `Enter` fires `change`; the renderer repaints only if the
  document actually changed, and the answer says whether a control took the key,
  so the shell can leave the rest alone. The key event now carries `key`, which
  the event loop could not express before (`EventLoop::dispatch_with`). When the
  last click went into an isolated cross-site frame, the browser sends the key
  into that child's own renderer instead (`Session::focused_child`), and a click
  outside every box gives the keyboard back to the page. The in-process engine
  (explicit test opt-in) takes the same path, so the app and that engine agree.
  The shell
  puts the page's keyboard **before** its old Google-only text hack — that
  fallback now only runs for pages that do not take the key themselves, so the
  demo search box still works. Evidence: `typing_edits_the_focused_input`,
  `a_click_off_the_control_takes_the_keyboard_back`,
  `a_key_event_carries_its_key_and_edits_precede_input`,
  `a_named_key_edits_nothing_but_is_still_the_control_s_own` (page level), and
  `a_key_goes_to_the_focused_frame` (process level: a click into the frame focuses
  its control, the key reaches the frame's own document and an `input` handler
  there repaints its box blue, while the page outside the box never changes; a
  later click outside the box leaves the next key to nobody).
  **Forms submit as navigation requests.** A `get` form (the default) is
  encoded as `application/x-www-form-urlencoded` — every successful control in
  document order (`input` of a data type, `checkbox`/`radio` only when checked,
  `select` with its selected option, `textarea`), skipping nameless and disabled
  ones — and resolved against the document's URL: the encoded query replaces the
  action's own query and any fragment is dropped, exactly as a browser builds
  it. The request is then recorded like `location.assign`, so the embedder loads
  it and a form inside an isolated frame keeps that frame and its process. The
  triggers are a click on a submit control (`input type=submit|image`, or a
  `<button>` whose type is absent or `submit`), `Enter` in a field of a form
  (`Enter` in a `textarea` is a newline) and `form.submit()`. A `post` form
  sends the same encoding as its **body** with
  `Content-Type: application/x-www-form-urlencoded`, never as a query — its
  fields would otherwise land in URLs, history, logs and referrers. Only the
  submit button that was actually pressed contributes its name and value
  (`form.submit()` presses none). There is no draft/`enctype`/`formaction`/
  `target`, no constraint validation, and since `preventDefault` does not exist a
  handler cannot cancel a submit. Evidence:
  `a_get_form_encodes_its_successful_controls`,
  `a_get_form_without_action_goes_back_to_its_own_url`,
  `a_post_form_sends_its_encoding_as_the_body`,
  `form_submit_does_not_send_a_submit_button` and
  `a_select_sends_its_selected_option` (context level),
  `clicking_a_submit_button_sends_its_form`,
  `enter_in_a_field_submits_its_form`,
  `a_form_without_action_goes_back_to_its_own_url` and
  `a_pressed_submit_button_sends_its_own_name_and_value` (page level), and
  `a_form_in_an_isolated_frame_is_submitted_through_the_browser` plus
  `a_post_form_in_an_isolated_frame_sends_its_body_through_the_browser` (process
  level: clicking the frame's own submit button makes the browser fetch
  `https://frame.test/result.html` — as a `POST` with body `go=send` for the
  second — and load it into the **same** child: red in the frame's box, one
  child frame, the tab's URL unchanged).
  **A request can carry a body (post transport).** `FetchRequest` now describes
  the method and the body, not just a URL: `ResourceRequest::post` carries the
  encoded body, the broker adds `Content-Type: application/x-www-form-urlencoded`
  and keeps attaching the engine's identity headers (`Origin`, `Referer`,
  `Cookie`), and `UreqFetcher` sends it with `post`. A transport that cannot send
  a body refuses the request instead of dropping it (the `Fetcher` default), and
  a redirect after a submission is followed as a plain `GET` with no body, as a
  browser does. The navigation request itself travels as
  `NavigationRequested { url, method, body }` and reaches the frame loader as a
  `FrameRequest`, so a form submitted in an isolated frame is fetched by the
  browser's broker, in that frame's process, with no body passing through the
  parent renderer. Evidence: `a_post_request_reaches_the_fetcher_with_its_body`
  (the broker forwards method, body and content type, with the document's
  origin) and the two process tests above.
  **CSP: whether a script may run (first phase-5 slice).** A document's policy
  comes from its `Content-Security-Policy` response header (several headers are
  joined, and the first policy that says anything about scripts is the one
  enforced) or, only when no header carried one, from a `<meta
  http-equiv="Content-Security-Policy">`. `script-src` decides, with
  `default-src` as its fallback for a policy that never names `script-src`. The
  sources understood are `'none'`, `'self'`, `'unsafe-inline'`, `*`, a scheme
  (`https:`), and a host with optional scheme and port (`cdn.example`,
  `*.cdn.example`, `https://cdn.example:8443`); `'self'` compares origins, and
  `*.cdn.example` matches subdomains only. Enforcement covers inline classic
  scripts, external classic scripts and ES modules: a blocked script never runs
  (an external one is not even fetched), the document's console gets
  `CSP: script blocked by script-src (…)`, and `NavigationReport::scripts` counts
  only what actually ran. Nonces, hashes and `'strict-dynamic'` are not
  understood — they are ignored rather than honoured, so a policy that relies on
  them restricts only what its listed sources allow and never widens. Evidence:
  `an_inline_script_is_blocked_by_script_src_none`,
  `an_inline_script_runs_with_unsafe_inline`, `a_meta_policy_blocks_inline_scripts`,
  `a_policy_without_script_src_or_default_src_is_ignored`,
  `default_src_is_the_fallback_for_scripts`,
  `self_allows_the_documents_own_scripts_and_nothing_else`,
  `a_scheme_source_allows_any_host_on_that_scheme`,
  `a_host_source_carries_its_scheme_and_port`,
  `a_wildcard_subdomain_source_matches_subdomains_only` and
  `a_csp_header_blocks_the_page_scripts` (header → both inline and external
  blocked, nothing counted, both blocks reported).
  **Inline styles need `'unsafe-inline'`.** A `<style>` element is dropped by
  `collect_css` (reported once, `CSP: style element blocked by <directive>
  (missing 'unsafe-inline')`) and a `style` attribute is skipped by the cascade
  (`swiftforge_css::set_inline_styles`, set on every render from the document's
  policy, restored to true by the static `load_html` path, which has no policy).
  The attribute stays readable from script — only its effect is suppressed — and
  nonces/hashes are not understood, so `'unsafe-inline'` is the only way a page
  gets inline styles back. Evidence: `a_style_element_needs_unsafe_inline`
  (white under `style-src 'self'`, green with `'unsafe-inline'`, block reported),
  `a_style_attribute_needs_unsafe_inline` (`style-src 'none'` white, adding
  `'unsafe-inline'` green) and `without_a_style_policy_inline_styles_apply`.
  **A frame's policy governs what its process asks for.** A renderer lists its
  document's subresources (`resources::collect`) and asks the browser for each
  one; that list is now filtered by the document's own policy first
  (`allow_stylesheet`, `allow_image`, `allow_external_script`), so a refused
  stylesheet, image or classic script is **never requested** — the browser never
  sees the URL — and the refusal is sent as `Message::Console`. Frames' console
  output was invisible before: `Session::pump_children` now forwards each child's
  new console lines into the tab's console, so a frame's policy refusals and
  script errors are visible from the tab. Evidence:
  `a_frame_policy_blocks_its_subresource_requests` (process: a frame served with
  `style-src 'none'; img-src 'none'` never asks for its `/s.css` or `/a.png`,
  both refusals reach the tab's console, and the frame still exists as a child
  process — its own `style-src 'none'` also drops the inline `style` that painted
  it, which the test now respects; the control without the header asks for both
  and paints).
  **A document's policy travels with it into its process.** Until this step a
  renderer-loaded document only ever saw its own `<meta>` policy: the response
  header stayed with whoever fetched the document, so an isolated frame's header
  CSP was lost on the way to its process and its scripts ran unrestricted. The
  chain now carries it: `ResourceReply` keeps the frame's response headers, the
  browser forwards them in `LoadDocument` (`Session::load_with_headers`,
  also used for reloads), the renderer calls `set_csp` before anything runs (the
  header wins over `<meta>`, as in `navigate`), and the shell does the same for a
  top-level document (`RemotePage::load_url` passes the fetch's headers).
  Evidence: `a_frame_header_policy_blocks_its_scripts` (process: a frame served
  with `script-src 'none'` never navigates — the browser is asked for its
  document only — while the same document without the header navigates the
  frame, so the policy, not something else, is what stopped it). Subresources
  and images of an isolated frame are still not fetched by its own process, so
  there is nothing else for its policy to police there yet.
  **`img-src` and `style-src`: passive subresources.** Same grammar, with
  `default-src` as fallback; the message names the directive that actually
  decided (`directive_sources` now returns it), so a page under `default-src`
  reports `default-src`, not `img-src`. Images are checked **before** any bytes
  are fetched and before a `data:` URL is decoded, so `img-src 'none'` blocks an
  inline image too. Stylesheets are fetched during navigation, before the page
  exists, so the policy is read there from the response header (or the `<meta>`
  when the header carried none, read from the parsed document) and the refusals
  are reported on the page's console once it exists. Inline `<style>` blocks and
  `style` attributes are **not** policed (`style-src 'unsafe-inline'` semantics
  are not implemented). Evidence: `img_and_style_policies_take_self_and_default_src`,
  `a_data_image_is_blocked_by_img_src_none` (blocked: nothing decoded; control:
  the same document decodes its image),
  `an_image_from_a_disallowed_origin_is_not_fetched`,
  `a_stylesheet_from_a_blocked_source_is_not_applied` (pixel stays white under
  `style-src 'none'`, turns green without a policy) and
  `a_meta_style_src_policy_blocks_a_stylesheet`.
  **`connect-src`: what a document's script may reach.** Same grammar, with
  `default-src` as fallback. The policy travels with the document: `set_csp`
  installs it on the document's `WebState` (header and `<meta>` both), and
  `fetch` consults it before anything else — a refused destination is **never
  contacted**, the promise rejects with `TypeError: Failed to fetch` (a page must
  not be able to read a body by ignoring the status) and the console gets
  `CSP: fetch blocked by connect-src (<url>)`. `XMLHttpRequest` is a stub that
  answers 200 without touching the network, so there is nothing for the policy to
  police there yet. The directive lookup moved to one shared helper
  (`swiftforge_net::csp::directive_sources`), used by `script-src`'s siblings:
  `frame-src`, `frame-ancestors` and `connect-src`. Evidence:
  `connect_src_none_refuses_every_destination`,
  `connect_src_self_allows_only_the_documents_origin`,
  `default_src_is_connect_src_fallback`, `connect_src_wins_over_default_src`,
  `a_policy_without_connections_has_no_connect_policy` (net),
  `a_fetch_to_a_refused_destination_is_never_made` (webapi: no request reaches
  the fetcher, the refusal is reported and the promise rejects),
  `a_fetch_to_an_allowed_destination_is_made`,
  `a_document_without_a_connect_policy_is_unrestricted`, and
  `a_connect_src_policy_reaches_the_documents_fetch` (page: the document's own
  policy reaches its script's `fetch`).
  **Mixed content is blocked, not policed by policy.** `swiftforge_origin::is_mixed_content(document, target)`
  answers whether an `https` document is loading `http` (or `ws`) content. It is
  checked **before** any policy, at every place a document loads something:
  classic scripts, stylesheets during navigation, images, frames, and `fetch` (a
  refused fetch is still a rejected promise). No policy can re-enable it, and it
  reports `Mixed content: blocked <url> (loaded by an https document)`. The
  renderer inherits the checks through the page's own `allow_*` methods, so an
  isolated frame is covered too. Evidence:
  `an_http_script_is_not_fetched_by_an_https_document`,
  `an_http_stylesheet_is_not_applied` (white, block reported),
  `an_http_image_is_not_fetched`, `an_http_frame_is_not_created` and
  `an_https_subresource_of_an_https_document_is_fine` (page), plus
  `an_https_document_cannot_fetch_http` and
  `an_http_document_may_still_fetch_http` (webapi). Top-level navigation to
  `http` is not mixed content and is left alone; there is no upgrade-insecure-
  requests, so an `http://` subresource is blocked rather than retried over TLS.
  **`frame-src`: what a document may frame.** The same source grammar, from the
  *parent's* policy, with `child-src` and then `default-src` as fallbacks
  (`frame-ancestors` has none). The page checks it itself, so a blocked frame is
  never fetched, never rendered here and never handed to the browser as an
  isolated frame: its box stays as the parent painted it and the console gets
  `CSP: frame blocked by frame-src (<url>)`. `srcdoc` frames are not checked
  (`about:srcdoc` is not a network URL). While wiring this we found and closed a
  real gap: a document loaded by the renderer never had its `<meta>` policy
  applied at all, so an isolated document's own `<meta>` CSP was ignored; the
  renderer now applies it before anything runs, like the browser does for a
  header. Evidence: `frame_src_blocks_a_frame_from_a_disallowed_origin`,
  `child_src_and_default_src_are_frame_src_fallbacks`,
  `a_policy_that_never_names_frames_leaves_them_alone`,
  `an_isolated_frame_from_a_blocked_source_is_not_reported`,
  `a_local_frame_from_a_blocked_source_is_not_created` (page) and
  `a_meta_frame_src_policy_stops_the_isolated_frame` (process: `<meta>` policy,
  no frame fetch, no child process, box white).
  **`frame-ancestors`: whether a document may be embedded.** The same source
  grammar as scripts, read from the frame document's own CSP header, with **no**
  `default-src` fallback: `frame-ancestors 'none'` refuses every ancestor.
  Enforcement sits with whoever holds both the frame's response headers and its
  ancestor's URL — the page itself for a same-site frame it renders, and the
  browser for an isolated frame (`ResourceReply` now carries the response
  headers). A refused frame leaves its box as the parent painted it, no child
  renderer is spawned, and the console gets `frame <url>: refused to be framed
  (Content-Security-Policy: …)`; a frame that navigates into a refusing document
  keeps its previous document.   **Every** ancestor must be allowed, not just the nearest one: each session
  knows the documents above it (`ancestors`, outermost first, empty for a tab),
  the browser passes the chain down to a child frame, and a page passes it to a
  frame it renders itself. A document that lists only the frame embedding it
  directly is therefore still refused when the tab two levels up is not listed.
  A top-level document's `frame-ancestors` has no effect because nothing embeds
  it (an empty chain allows). Evidence: `an_outer_ancestor_can_refuse_the_frame`
  (net: same headers, allowed with one ancestor and refused with two),
  `a_nested_frame_must_be_allowed_by_every_ancestor` (page: tab → b.test →
  c.test rendered in-process, white until the tab is listed) and
  `a_nested_isolated_frame_must_be_allowed_by_every_ancestor` (process: two
  levels of isolated frames, the grandchild requested in both cases and only
  composited green when both ancestors are listed). Evidence: `a_policy_without_frame_ancestors_allows_framing`,
  `frame_ancestors_none_refuses_every_ancestor`,
  `frame_ancestors_self_allows_the_documents_own_origin`,
  `frame_ancestors_takes_hosts_and_wildcards`,
  `framing_refused_reads_the_response_header` (net), and
  `a_frame_that_refuses_its_ancestor_is_not_created` (page, with a control that
  the same document *is* framed without the header) and
  `a_frame_that_refuses_its_ancestor_is_not_composited` (process: reported, no
  child process, box stays white).
  **CORS preflight for non-simple requests.** `fetch(url, init)` reads
  `init.method`, `init.body` and `init.headers`. A method the engine does not
  know falls back to `GET`. `GET`/`HEAD`/`POST` are CORS-simple and are sent
  directly, unless the page also sets a header outside the CORS safelist
  (`accept`, `accept-language`, `content-language`, and `content-type` only for
  `application/x-www-form-urlencoded`, `multipart/form-data` or `text/plain`).
  Any other cross-origin request is preflighted: an `OPTIONS` carrying `Origin`,
  `Access-Control-Request-Method` and — when the page set unsafe headers —
  `Access-Control-Request-Headers` (lowercase names, sorted, deduplicated) goes
  first, and the real request is sent **only** when that answer is 2xx, has an
  `Access-Control-Allow-Origin` matching the document, an
  `Access-Control-Allow-Headers` covering every requested header (or `*`) and,
  for a non-simple method, an `Access-Control-Allow-Methods` listing it (or
  `*`). A header-only preflight therefore needs no `Allow-Methods` entry: adding
  a header to a simple method cannot make it more dangerous. Otherwise the
  promise rejects with `TypeError: Failed to fetch` and the console gets
  `CORS: preflight for PUT <url> blocked (<why>)`. Same-origin requests are never
  preflighted, and `Access-Control-Max-Age` is ignored (every non-simple request
  asks again). A header the engine owns is **dropped, not honoured** — `cookie`,
  `host`, `origin`, `referer`, `content-length`, `connection`, `te`, `trailer`,
  `transfer-encoding`, `upgrade`, `via`, `date`, `keep-alive`, `accept-charset`,
  `accept-encoding`, the two `access-control-request-*`, and anything starting
  `proxy-` or `sec-` — so the page cannot become the source of its own identity
  headers. `swiftforge_net::Method` grew `Head`/`Put`/`Delete`/`Patch`/
  `Options` with `as_str`/`is_simple`/`parse`; the ureq client sends all of them,
  `OPTIONS` included (ureq has no `options` builder, so the preflight is built
  from its `http` types and run through the agent — same headers, no body).
  Evidence:
  `a_simple_get_is_not_preflighted`,
  `a_cross_origin_put_is_preflighted_and_needs_allow_methods` (only `OPTIONS` is
  sent, the refusal is reported),
  `a_preflight_that_allows_the_method_lets_the_put_through` (`OPTIONS` then
  `PUT`, body carried, nothing logged), `a_same_origin_put_skips_the_preflight`
  and `an_unknown_method_falls_back_to_get`;
  `a_safelisted_header_needs_no_preflight`,
  `a_custom_header_is_preflighted_and_needs_allow_headers` (only `OPTIONS`, with
  `Access-Control-Request-Headers: x-token`, and a refusal naming the header),
  `a_preflight_that_allows_the_header_lets_the_request_through`,
  `a_forbidden_header_cannot_be_set` (`cookie`/`host`/`origin` never reach the
  wire and are not even asked for) and `a_non_simple_content_type_is_preflighted`;
  `the_http_client_sends_an_options_preflight` and
  `the_http_client_sends_a_put_with_its_body` drive `UreqFetcher` against a
  loopback server, which receives `OPTIONS /api` with `Origin` and
  `Access-Control-Request-Method: PUT`, then `PUT /api` with its body.
  **CORS on `fetch` (first phase-5 slice).** A `fetch` response is readable
  when the target is same-origin, or when the response carries
  `Access-Control-Allow-Origin` equal to the document's origin (or `*`, the last
  header winning as in a browser). Otherwise the promise **rejects** with
  `TypeError: Failed to fetch` and the refusal is written to the console
  (`CORS: fetch to … blocked`), so a page cannot get a cross-origin body by
  ignoring the status — the body never leaves the interpreting code. Identity
  headers stay the engine's (`Origin`, `Referer`, cookies), unchanged by this
  check. A document with an opaque origin (`file://` fixture, mirror) is not
  policed, as before, so local pages still load their own data. Deliberate
  subset: no preflight (`OPTIONS`), no `mode`/`credentials` distinction (the
  engine's requests are always credentialed and the cookie jar is partitioned
  per site, so `*` is accepted as well as an exact echo), no
  `Access-Control-Expose-Headers`/`Max-Age`, and subresource loads (images,
  scripts, styles, frame documents) are not CORS-checked — see the next
  subsection for why that is the browser's behaviour and not a hole. Evidence:
  `a_cross_origin_fetch_without_cors_is_refused` (rejected + console line),
  `a_cross_origin_fetch_allowed_by_the_server_is_readable`,
  `a_wildcard_allow_origin_is_accepted` and
  `a_same_origin_fetch_needs_no_cors_header`.
  **Subresources are not CORS-checked, and nothing can read them back.** A
  cross-origin `<script src>`, `<link rel=stylesheet>` or `<img>` loads without
  CORS, exactly as on the web: CORS on those would break every CDN page, and the
  spec only demands it for `@font-face` and for read-back surfaces. So the
  question is not "are subresources CORS-checked" but "can page script read a
  cross-origin subresource's bytes", and today it cannot: there is no
  `document.styleSheets` and no `cssRules` (`CSSStyleSheet` is a stub with
  `replaceSync`/`insertRule`), no script-visible `<canvas>` and no
  `CanvasRenderingContext2D`, and an external script's element holds the markup,
  never the fetched body. `fetch` stays the single read path and it is
  CORS-checked. Evidence: `cross_origin_subresources_load_without_cors` (the
  cross-origin script runs, the cross-origin stylesheet paints, not one `CORS`
  line) and `page_script_cannot_read_a_cross_origin_subresource` (all four read
  surfaces absent). That second test is a **guard**: adding a canvas, `cssRules`
  or a fonts pipeline makes it fail, which is the moment `@font-face` must be
  given a CORS check before the surface ships.
  **Referrer policy (phase 5).** A document now decides how much of its URL
  travels with its requests. `ReferrerPolicy` (in `swiftforge-origin`) is the
  eight policies of the spec, parsed from a header whose **last understood**
  token wins (an unknown token never cancels an earlier one), and the engine
  default stays `strict-origin-when-cross-origin`. The decision lives in one
  function, `referrer_for_policy`, which both the broker (subresources, form
  submissions, frame documents) and the page's `fetch` call, so the response
  header a document arrived with decides for every request it makes:
  `no-referrer` sends nothing, `origin` sends the origin even same-origin,
  `same-origin` sends nothing cross-origin, `unsafe-url` sends the full URL, and
  every `*origin*` policy refuses to leak a URL from https to http. A full-URL
  referrer is stripped of its fragment and userinfo before it is ever sent
  (the old fixed policy passed the initiator URL through untouched). A policy
  belongs to one document: a new document starts from the engine default, so a
  navigation cannot inherit the last page's choice. Script cannot choose one —
  `referer` named in `init.headers` is dropped as engine-owned, and nothing a
  page sets can raise its own policy. Evidence: `referrer_policy_matrix`,
  `a_full_url_referrer_drops_fragment_and_userinfo`,
  `opaque_initiators_never_send_a_referrer`,
  `a_policy_header_is_a_list_and_the_last_understood_token_wins` (origin crate);
  `the_documents_referrer_policy_is_honoured`,
  `a_downgrading_request_sends_no_referrer_by_default` (broker);
  `the_documents_referrer_policy_reaches_its_subresources` (navigation);
  `no_referrer_sends_nothing_at_all`,
  `origin_sends_only_the_origin_same_origin`,
  `same_origin_policy_withholds_the_referrer_cross_origin`,
  `unsafe_url_sends_the_full_url_cross_origin`,
  `a_page_cannot_override_the_referrer_with_a_header` (script `fetch`).
  A document can also set its policy with `<meta name="referrer">`. The meta is
  read only when the response carried no `Referrer-Policy` (a header always
  wins), its `content` is parsed like a header value (a list, last understood
  token winning), the last such `<meta>` in tree order wins, and an unknown
  `content` leaves the engine default in place rather than guessing. Evidence:
  `a_meta_referrer_policy_applies_when_no_header_did`,
  `a_response_header_beats_the_meta_referrer`,
  `an_unknown_meta_referrer_leaves_the_engine_default` (navigation) and
  `the_meta_sets_the_documents_policy`, `a_response_header_still_wins`,
  `the_last_understood_meta_wins_and_an_unknown_one_is_skipped`,
  `a_meta_that_is_not_about_the_referrer_is_ignored` (page).
  In the app the policy also crosses the process boundary. The renderer is the
  only side that parses the document, so its commit message now carries the
  document's effective policy as its wire token (`DidCommit { …, referrer_policy }`),
  the browser keeps it for the session, attaches it to every subresource request
  it makes for that document, and the broker composes the referrer from the
  document URL and that policy (`fetch_resource_with_policy`). A renderer
  therefore chooses among the eight policies for its own document but never
  hands over a referrer value, and the policy cannot make it send another
  origin's URL. The commit is now sent **before** the resources it governs: it
  used to leave with the first frame, after the subresource requests (and a
  script's `fetch`) had already been made, which is too late for a policy to
  apply. Evidence: `the_policy_the_documents_process_reports_is_applied`
  (broker); `meta_referrer_policy_reaches_the_browser_broker` and
  `a_document_without_a_meta_referrer_sends_the_default_referrer` (the whole
  chain — C ABI, browser, real renderer process, loopback server: a document's
  subresource request carries no `Referer` under the meta, and the document URL
  without it).
  `rel="noreferrer"` on a link is read wherever a navigation happens. A link
  followed **inside a frame** is loaded by the engine, which asks for
  `no-referrer` for that one document request
  (`Fetcher::fetch_with_referrer_policy`, which the broker implements by passing
  the policy to `fetch_resource_with_policy` while still composing every other
  identity header). A **top-level** link is loaded by the embedder, so the
  navigation now travels whole: `sf_page_click_navigation` fills an
  `SFNavigation { url, referrer_policy, target }` (`sf_page_click` keeps
  answering with the URL alone, so its ABI is unchanged), and
  `sf_page_load_url_with_referrer_policy` applies that policy to the document
  request — the one place a top-level navigation would otherwise leak the
  previous document's URL. Under `SF_RENDERER` the whole navigation crosses in
  the click's own answer (`QueryKind::Click` → `QueryValue::Click(LinkInfo)`),
  so a click is one round-trip and the `DidCommit` policy chain is untouched.
  A pointer move is likewise one request: `QueryKind::Pointer` answers with
  `QueryValue::Pointer { changed, link }`, so the `:hover` repaint and the link
  preview share a round-trip instead of asking twice. Over an isolated frame the
  browser relays the move in the frame's own coordinates and answers with
  `link: None`: the child repaints, the top document keeps owning the preview.
  A click with new-tab intent (⌘-click, middle click) is its own query,
  `QueryKind::ClickInNewTab`: the browser relays it into the frame in frame
  coordinates and returns the frame's link to the embedder without loading it
  there, so the shell opens a tab and the frame keeps its document. A followed
  click on a link that names a tab (`_blank` or any name) in an isolated frame
  is likewise returned to the embedder, while `_self`, `_parent` and `_top`
  stay in the frame. In process the document request is made
  by a transport with no identity, so there the policy has nothing to suppress.
  Evidence: `a_top_level_link_carries_its_policy_to_the_load` (remote: the plain
  link sends the document URL, the `rel` link sends nothing),
  `a_link_with_rel_noreferrer_reports_its_policy` and
  `a_link_without_rel_noreferrer_names_no_policy` (C ABI), plus
  `a_frame_link_with_noreferrer_asks_for_no_referrer` and
  `a_frame_link_without_noreferrer_sends_the_documents_referrer` (page).
  What is still missing: `rel="noreferrer"` on a `<form>` is not read; `rel` is
  read on `<a>` only, not on `<area>`; and a nested frame document does not get
  a policy of its own (it shares the browsing context's `page_url` and policy,
  exactly as it already shares the URL it resolves against).
  **Storage quotas (phase 5).** The two places a page accumulates data are now
  bounded, and each bound is enforced where the data lives rather than inside
  the renderer. Web Storage keeps one budget of 5 MiB per origin and per area
  (`localStorage` and `sessionStorage` never share a backend, and neither do
  two origins), counting keys and values in UTF-16 code units — the encoding
  the API stores — with the running total maintained on every write instead of
  recomputed, because a page writing many small keys would otherwise pay a
  full scan per write, which is the denial of service the quota exists to
  prevent. A `setItem` that would exceed the budget raises
  `QuotaExceededError` and leaves the store untouched (the size of the value
  being replaced is freed first, so rewriting a key at the same size always
  fits), while `removeItem` and `clear` always work, so a full origin can
  always make room. The cookie jar rejects a `name=value` pair over 4096 bytes
  (`CookieError::TooLarge`), keeps at most 180 cookies per domain and 3000
  overall, and when it must evict drops expired cookies first and then the ones
  stored longest ago (re-setting a cookie counts as fresh). Evidence:
  `a_cookie_over_the_size_cap_is_rejected`,
  `the_per_domain_cap_evicts_that_domains_oldest_cookie`,
  `the_total_cap_evicts_the_oldest_cookies_overall`,
  `expired_cookies_are_evicted_before_live_ones` (jar);
  `a_write_past_the_quota_throws_and_changes_nothing`,
  `a_refused_overwrite_leaves_the_previous_value`, `the_quota_is_per_origin`,
  `local_and_session_storage_have_separate_budgets` (Web Storage). What is still
  missing: nothing evicts *Web Storage* entries on its own (the spec leaves that
  to the user agent, and there is no per-profile budget to account against), and
  the limits are fixed constants rather than a configured quota.
  **Same-origin policy for frame access (first phase-5 slice).**
  `contentDocument` and `contentWindow` answer `null` when the frame's URL is a
  different origin from the reading document — whether the frame has loaded or
  only carries a `src` attribute — instead of handing over a document. A frame
  with no URL (`srcdoc`, `about:blank`) inherits its parent's origin and stays
  readable, and mirror/path documents (fixtures) have no origin to compare and
  stay readable, so only a real cross-origin frame is refused. Evidence:
  `a_cross_origin_frame_is_not_readable_from_script` (both properties are
  `null`) and `a_same_origin_frame_stays_readable`. This surfaced a bug in the
  interpreter: a `null` returned by the host was treated as "property not
  found" and fell through to the prototype chain, so no host property could
  ever really be `null`; `None` now means "not found" and an explicit `null`
  is a value. The whole workspace suite was re-run against that change.
  What is still missing: `multipart/form-data` (a file input cannot be sent),
  `enctype` or any encoding other than url-encoded, the
  `formaction`/`target`/validation parts of the form model, cancelable submits,
  `window.location = …`
  and `location.hash = …` (writes to the window object, not to our location
  object, so they are still plain properties); the keyboard has no caret,
  no selection, no `preventDefault` and no `document.activeElement`, `Tab`
  focus order is not walked, IME and dead keys are not composed, and a page with
  no focused control receives no key events at all; the script-level frame model
  is still a same-process document (readable only same-origin). What has landed
  since is listed above: `frame-ancestors` checked against every ancestor,
  `frame-src`/`connect-src`/`img-src`/`style-src`, mixed content, CORS with
  preflight and page-set request headers, `Referrer-Policy`, and bounded storage.
  Still absent:
  permission prompts, a caret/selection, `<meta name="referrer">`
  and `rel="noreferrer"`. Invariant 1 therefore now holds by construction for the frame
  *document* in the app (the parent's renderer never receives it), frame access
  is policed, and keys reach a frame's document without passing through the
  parent; it remains open for everything phase 5 owes. Blast
  containment (invariant 2) remains met.

## Phase 5 status (partial, 2026-12-07)

Landed, each with tests:

- **CSP subset** enforced for the document and its frames: `script-src` (inline,
  external and module scripts), `connect-src` (`fetch`), `img-src`,
  `style-src` including inline `<style>`/`style` attributes, `frame-src`, and
  `frame-ancestors` checked for every ancestor. The policy follows a document
  into its own renderer process.
- **CORS for `fetch`**: cross-origin responses readable only with a matching
  `Access-Control-Allow-Origin`; non-simple methods/headers preflighted with
  `OPTIONS`; page-set request headers limited to a safelist plus an opt-in.
- **Same-origin policy, partial**: a cross-origin frame's
  `contentDocument`/`contentWindow` answer `null`; `fetch` is the only read path
  and it is checked. There is no `document.styleSheets`/`cssRules`, no script
  canvas and no `@font-face`, so those read-back surfaces do not exist.
- **Mixed content** blocked, and **`Referrer-Policy`** (header, else the last
  understood `<meta>`) applied by the broker, which composes the referrer so a
  renderer cannot forge it; `rel="noreferrer"` honoured on links.
- **Storage quotas** in the browser-side store: 5 MiB per origin per Web Storage
  area with `QuotaExceededError`, and cookie caps (4096-byte pair, 180 per
  domain, 3000 total, expired-first eviction).
- **Brokered subresources**: in the out-of-process page the renderer asks the
  browser for documents and subresources; the browser owns sockets and the
  cookie jar.
- **Per-renderer limits are enforced by the browser** (`swiftforge-browser`):
  `RendererLimits` — nodes per document, resident memory, CPU per document, hang
  timeout and `max_backlog_bytes` — is set on `RendererCommand` and owned by the
  process host, so the renderer cannot relax it. Node counts come from the `FrameState` the
  renderer already reports; memory and CPU are read from the child with
  `proc_pid_rusage` (macOS) rather than self-reported, CPU as the timebase-
  converted user+system ticks since the document was handed over; a document
  still loading with no message for the hang timeout marks the renderer stuck,
  and writes the pipe has not taken are bounded by `max_backlog_bytes`: a frame
  the pipe has no room for waits in the transport's outbox rather than failing
  (a paused or SIGSTOPped renderer loses nothing and resumes at the exact byte
  it stopped at), so a backlog past that budget means the process has stopped
  reading — the same stall, the same crash path. The transport itself keeps no
  budget and has no `Busy` refusal: a peer that is not reading is not asking for
  anything either, so the engine that owns the process owns the patience, and
  `pending_bytes` is how it sees the queue.
  Any breach kills the process and takes the crash path (crash page, then
  reload), so the tab recovers and the browser survives. The browser's reason
  travels with it: the crash page names the limit, a crash or the hang, and the
  shell shows the same text (`sf_page_crash_reason`), so a kill is never hidden
  behind a generic "stopped". The crossing is tested from both ends:
  `ffi_remote::c_abi_reports_why_the_renderer_died` kills a real renderer and
  reads its reason back through the C ABI,
  `LoadErrorTests.testTheStatusLineCarriesTheRenderersOwnReason` covers the
  shell's line. An idle tab is never killed for silence, but it is not left to
  grow the outbox either: the backlog check runs on every pump whatever the tab
  is doing, so a stopped reader is caught with no load in flight. Tests:
  `limits::the_browser_kills_a_renderer_that_exceeds_its_node_limit`,
  `…_memory_limit`, `…_cpu_budget`,
  `the_watchdog_kills_a_renderer_that_stops_responding`,
  `a_quiet_renderer_is_not_killed`, `a_query_to_a_stalled_renderer_kills_it`,
  `a_limit_kill_with_no_document_keeps_its_reason`,
  `a_shared_process_killed_for_a_limit_leaves_the_other_tab_recoverable`,
  `the_default_limits_do_not_kill_a_normal_page`,
  `hang_clock::a_deferred_write_does_not_push_the_hang_clock_forward`,
  `write_backlog::writes_piling_up_past_the_budget_take_the_crash_path`,
  `idle_backlog::an_idle_tab_whose_writes_pile_up_takes_the_crash_path`,
  `write_backlog::the_default_budget_does_not_kill_a_slow_renderer_that_progresses`
  (a 12 MiB document part-written and a 6 MiB one queued whole behind it, on a
  `SIGSTOP`ped but progressing renderer, stay under the default 8 MiB), plus the
  `process_usage_matches_a_busy_loop` and `the_crash_page_names_the_reason`
  unit tests. Enforcement runs while the browser pumps the process, which is
  enough because a renderer only works when spoken to; a limit already crossed
  is acted on at that tab's next pump, or at any pump of a tab sharing its
  process.

Still open (not claimed as done):

- The **full same-origin policy** for every surface (`window.open`, timers,
  event objects, frame-to-frame messaging beyond the checked paths).
- **Permission prompts** (camera, microphone, geolocation, notifications,
  clipboard, persistent storage): none are implemented, so nothing is granted.
- **CSP nonces, hashes and `'strict-dynamic'`**; CSP reporting
  (`report-uri`/`report-to`).
- **HSTS**, certificate pinning, OCSP.
- **Download policy** (there is no download path yet).
- The **security fixtures**, WPT subset and `cargo-fuzz` targets required by the
  acceptance criteria.

## Non-goals

Chrome-grade defenses (site isolation for all frame types on day one, CET,
spectre mitigations, renderer hardening like seccomp-bpf) and any performance
work beyond what the profile needs. This ADR does not add features; it adds a
boundary and a policy.

## Open questions

1. Public-suffix list now, or conservative exact-host isolation first? (D4
   assumes conservative first.)
2. Shared-memory frames: IOSurface vs. anonymous `mmap` — pick during phase 3.
3. Permission UX: sheet per site vs. per feature, and where remembered grants
   live before the profile database exists (phase 5).
4. Whether Storage/Cache API belong to v1 or to the next profile.

## Verification

This ADR is documentation only; it changes no behaviour. Verification for the
phases above is listed per phase. For the document itself:

- `docs/decisions/0010-…` is linked from `docs/security/threat-model.md`.
- Each phase's exit criterion maps to at least one named test or fixture, so it
  can be checked mechanically when implemented.
- Nothing in `docs/standards/*` may claim a security property before its phase
  lands; the matrices are updated as phases complete, not in advance.
