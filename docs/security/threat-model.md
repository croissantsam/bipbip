# M10 — Security threat model & hardening

Status: research browser, **not** a secure general-purpose browser. This document
records the current posture and the plan; it is not a security audit.

## Architecture & isolation

Implemented (ADR 0010 phases 1–4):

- The engine runs in a separate **renderer process**: HTML, CSS, JS, layout and
  rasterization share one address space with each other, but not with the
  browser process, the network stack, the cookie jar, or the AppKit shell. A
  malicious page can exercise an engine bug inside the renderer, not with the
  browser's authority.
- **Process-per-site, shared by tabs of the site**: a renderer is bound to the
  site (`eTLD+1`) it was started for; every tab of that site is a document
  (target) in the same process, and a cross-site navigation moves the tab to a
  different process. A compromised renderer does not survive a change of site.
- **Sandboxed renderer** (macOS seatbelt, `(deny default)` allowlist applied
  before the first message): no network, no filesystem writes, no arbitrary
  reads, no arbitrary Mach lookups. All documents and subresources arrive from
  the browser over the IPC pipe, and script `fetch` is brokered. A platform
  without a sandbox implementation refuses to run the renderer at all
  (`--no-sandbox` is the explicit test override).
- **Crash containment**: a dead renderer shows a crash page in its tab and
  reload starts a fresh process; the browser, other tabs, history and the shell
  survive.

The design of record — process roles, IPC, origin/SOP/CORS/CSP policy,
storage/permissions, sandbox, phases and the target profile — is
[ADR 0010](../decisions/0010-process-isolation-and-origin-model.md). Its phase-4
status section records exactly what is and is not enforced.

Not a secure browser yet: frames exist and are painted, and a cross-site frame
is isolated (its own sandboxed renderer, composited by the browser) when the
embedder installs a frame loader — the Swift shell does. What is still open is
the rest of phase 5: the full same-origin policy, permission prompts, CSP
nonces/hashes and HSTS. Treat it as untrusted-input research software.

## Trust boundaries

- All downloaded HTML/CSS/JS/SVG/images are **untrusted**. Parsers must bound
  memory and recursion.
- The JS runtime is not a security boundary; it shares memory with the engine
  *inside the sandboxed renderer*. A renderer compromise must not be able to
  reach the network, the disk, or another site's document — that is what the
  process boundary, the site binding and the sandbox are for.
- The browser process parses the IPC stream from the renderer as untrusted
  input (length-capped, direction-checked framing).

## Current hardening (implemented)

- **Input size cap**: HTML input is truncated to 16 MiB before parsing
  (`InteractivePage::new`) to bound parse/memory cost.
- **DOM node cap**: `InteractivePage::set_max_nodes` (default 100k) bounds DOM
  growth for resource exhaustion resistance.
- **Call-depth guard**: the JS interpreter caps recursion (MAX_DEPTH 2000) and
  loops/microtasks have iteration guards to prevent runaway execution.
- **TLS validation always on**: the ureq fetcher never ignores certificate
  errors; unsupported schemes are rejected; only http/https/file are handled.
- **No privileged schemes**: local files load only via explicit file:// with a
  path; no `javascript:`/`data:` execution of privileged content.
- **No JIT**: removes a large class of memory-safety attack surface (for now).
- **Out-of-process engine + sandbox** (ADR 0010 phases 3–4): a separate
  renderer process per site, a seatbelt profile that denies network and file
  access, brokered subresources and script `fetch`, shared frames identified by
  a per-session token, and a tested crash page/reload path. The sandbox's
  denials are asserted against a live process, not just declared
  (`swiftforge-renderer/tests/sandbox.rs`).
- **Renderer entitlement separation**: the bundled renderer is signed with an
  empty entitlement set, the browser with network access, so a hardened-runtime
  build cannot hand the renderer the browser's authority.

## Known gaps / risks

- Mixed content is blocked (an `https` document may not load `http` scripts,
  styles, images, frames or `fetch`), and scripts are policed by CSP. No
  same-origin policy for most operations and no CSP beyond the directives listed
  below (phase 5): the renderer is isolated, but code inside it is not yet fully
  *policed*. What is enforced: frame access
  `contentDocument`/`contentWindow` answer `null` for a frame of another origin;
  a   cross-origin `fetch` response is readable only when it carries a matching
  `Access-Control-Allow-Origin`; a cross-origin non-simple request (`PUT`,
  `DELETE`, `PATCH`) is preflighted with `OPTIONS` and refused unless the answer
  allows the method; page-set request headers are limited to a safelist-plus-opt-in
  (a header the engine owns is dropped, an unsafe one must be allowed by
  `Access-Control-Allow-Headers`); subresource loads (images, scripts, styles)
  are not CORS-checked, as on the web, and no read-back surface exists for them
  (no `document.styleSheets`/`cssRules`, no script canvas, no `@font-face`) —
  `fetch` is the only read path and it is checked; and a document's
  `Referrer-Policy` decides how much of its own URL its requests carry (a
  `no-referrer` document sends none at all, a full-URL referrer never includes
  the fragment or the userinfo, no policy leaks an https URL to an http
  request, and script cannot raise it or set `referer` itself); and a
  document's `script-src` (header or `<meta>`) decides whether an
  inline, external or module script may run — a blocked script is never
  executed. Nonces, hashes and `'strict-dynamic'` are not understood, so a page
  relying on them gets only what its sources allow. A document can also refuse
  to be embedded (`frame-ancestors`), which the page and the browser both
  honour, with **every** ancestor checked (a frame that lists only its immediate
  parent is still refused when the tab above it is not listed), and a page's `frame-src`
  decides which URLs it may frame, so a blocked frame is never fetched. A
  renderer-loaded document now applies its `<meta>` policy too (it did not
  before). `connect-src` keeps a document's script from reaching a destination
  it was not given: a blocked `fetch` never leaves the engine. `img-src` and
  `style-src` do the same for images (including `data:`) and external
  stylesheets, and inline `<style>`/`style` attributes are suppressed unless
  `style-src 'unsafe-inline'` allows them. The
  policy also follows a document into its own process, so an isolated frame is
  policed by its own header CSP rather than only by its `<meta>`, and its process
  asks the browser for nothing its policy refuses. A frame's console (policy
  refusals, script errors) now reaches the tab's console. See ADR 0010.
- **Bounded storage** (phase 5): what a page can accumulate is capped where the
  data lives, not by the renderer. Web Storage allows 5 MiB per origin per area
  (keys and values counted as UTF-16), throws `QuotaExceededError` when a write
  would exceed it, and leaves the store untouched when it does; `localStorage`
  and `sessionStorage` have separate budgets, as do two origins. The cookie jar
  rejects a `name=value` pair over 4096 bytes, keeps at most 180 cookies per
  domain and 3000 overall, and evicts expired cookies before the oldest live
  ones, so a server that keeps answering `Set-Cookie` cannot grow it without
  bound. Evidence: the `cookies.rs` tests
  (`a_cookie_over_the_size_cap_is_rejected`,
  `the_per_domain_cap_evicts_that_domains_oldest_cookie`,
  `the_total_cap_evicts_the_oldest_cookies_overall`,
  `expired_cookies_are_evicted_before_live_ones`) and
  `swiftforge-host-tests/tests/storage_quota.rs`
  (`a_write_past_the_quota_throws_and_changes_nothing`,
  `a_refused_overwrite_leaves_the_previous_value`, `the_quota_is_per_origin`,
  `local_and_session_storage_have_separate_budgets`). See ADR 0010.
- Cross-site frames are isolated only when the embedder installs a frame
  loader, and the Swift shell now does (`sf_page_set_frame_isolation(true)` on
  the out-of-process page; the browser fetches the frame document through its
  broker). With it, the parent renderer never fetches or parses a frame
  document of another site: it reports the box, and a child renderer of the
  frame's site (its own sandboxed process, shared with tabs of that site) is
  composited by the browser. Production never uses the in-process engine; only
  a debug/test host may opt into it with `SF_RENDERER=in-process`, which has no
  second process and keeps rendering frames itself, and the script-level
  `contentDocument`/`contentWindow` model remains a same-process document.
  A click over an isolated frame's box is routed by the browser into that
  frame at frame-local coordinates, and a link the frame follows is loaded into
  the same child, so the frame's input never passes through the parent's
  renderer. A frame's own script navigation (`location.assign`/`replace`/
  `reload`) is reported to the browser, which fetches the new document and
  loads it into that same frame session, and a wheel over a frame's box scrolls
  that frame's own document instead of the page. A key now goes to whatever the
  last click focused, and when that click was inside an isolated frame the key
  is delivered to that child's renderer directly. A script's
  `location.href = …` assignment (like `assign`/`replace`/`reload`) only asks to
  navigate: the browser fetches the document. A form is encoded as
  `application/x-www-form-urlencoded` and submitted the same way — in the URL
  for a `get`, in the request body (`Content-Type`, sent by the broker's
  transport) for a `post`, so fields never appear in a URL for a submission
  that asked not to. An isolated frame's form stays in its frame, and only
  `multipart/form-data` and alternate encodings are still missing. A real
  caret/selection, a POST transport and the rest of the same-origin policy are
  the remaining phase-4/phase-5 work; ADR 0010 records
  invariant 1 as met for the isolated frame's document and its keyboard, and
  open for the script-level paths.
- Non-macOS platforms cannot confine the renderer yet; they fail closed (the
  renderer exits) rather than run unconfined.
- Renderer resource limits: the browser kills a renderer that exceeds its node
  count, its resident memory or its per-document CPU budget, or that stops
  answering while a document loads (ADR 0010, phase 5). Memory and CPU are the
  OS's accounting of the child (`proc_pid_rusage`), not the renderer's own, and
  the reason for the kill is shown on the crash page and in the shell. CPU is
  bounded both here and inside the renderer by its synchronous step and
  event-loop budgets.
- JavaScript memory is reference-counted, with a bounded trial-deletion cycle
  collector (ADR 0042). Cycles wider than the collection window, and anything
  held by an edge the collector does not enumerate (native closures, host
  tables, a suspended generator), are reclaimed only by an explicit full pass,
  so a long-running page can still grow toward the node cap.
- Parsers are subsets; fuzzing is not yet wired (planned: HTML/CSS/JS/URL).
- No certificate pinning and no HSTS yet; mixed content is blocked (see above).
- `Referrer-Policy` is read from the response header and, only when no header
  named one, from the document's `<meta name="referrer">` (last understood
  `<meta>` in tree order, unknown content ignored). In the app the renderer's
  commit carries the document's effective policy over IPC, so the browser
  broker applies a `<meta>` to the subresources it fetches for that document
  too — while still composing the referrer itself, so a renderer picks among
  the eight policies but cannot forge a value. A link with `rel="noreferrer"`
  is honoured on both paths: inside a frame the engine loads the document
  itself with `no-referrer`, and a top-level link reaches the embedder as
  `SFNavigation { url, referrer_policy }`, which
  `sf_page_load_url_with_referrer_policy` applies to the document request (the
  one that would otherwise carry the previous page's URL). Still open:
  `rel="noreferrer"` on a `<form>`, and `rel` on `<area>`.

## Fuzzing (planned)

Add `cargo-fuzz` targets for the HTML tokenizer/parser, CSS parser, JS parser,
and URL handling, with memory/resource limits, run in unprivileged environments.

## Reporting

Do not claim production security. Any security-relevant change must update this
file and add a regression test where feasible.