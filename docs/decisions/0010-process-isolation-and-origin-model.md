# ADR 0010 — Process isolation, origin model, and target profile

Status: **Proposed** (design accepted for discussion; no code changes yet)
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
  (RGBA8). Frames above half the IPC frame cap report `LimitExceeded` instead
  of trying to send, and are the reason phase 3b needs shared memory.

Evidence (`swiftforge-renderer/tests/process.rs`, driving the real binary):

- `renders_in_a_separate_process` — different PID, 200×150 RGBA frame, the
  document's `background-color` actually painted, `DidCommit` reported.
- `killing_the_renderer_is_contained_and_reload_recovers` — after `kill()` the
  session reports `Crashed`, `reload()` starts a new PID and renders the same
  document again.
- `viewport_resize_reaches_the_renderer` — `Resize` produces a frame at the new
  size.

Still open in phase 3: the shell still drives the in-process engine (the C ABI
is unchanged, but wiring it to `Session` and shipping the renderer inside the
app bundle is next); subresource fetches still happen in-process during
navigation (3c); frames are copied over the pipe (3b). The renderer does not run
page scripts yet and has no fetcher installed — its socket denial is the
sandbox's job (phase 4), so no isolation of network authority is claimed here.

A CSS gap surfaced while testing the renderer: `background: #ff0000` (shorthand)
paints nothing, while `background-color` paints correctly. Recorded in
`docs/standards/css.md` rather than worked around.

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
