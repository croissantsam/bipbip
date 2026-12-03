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

Not a secure browser yet: site isolation for frames does not exist (the engine
has no painted iframe at all), and policy (SOP/CORS/CSP/mixed content) is
phase 5. Treat it as untrusted-input research software.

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

- No same-origin policy for most operations, no CSP beyond scripts, and no
  mixed-content enforcement (phase 5): the renderer is isolated, but code inside
  it is not yet fully *policed*. What is enforced: frame access
  `contentDocument`/`contentWindow` answer `null` for a frame of another origin;
  a cross-origin `fetch` response is readable only when it carries a matching
  `Access-Control-Allow-Origin` (no preflight yet, and subresource loads are not
  checked); and a document's `script-src` (header or `<meta>`) decides whether an
  inline, external or module script may run — a blocked script is never
  executed. Nonces, hashes and `'strict-dynamic'` are not understood, so a page
  relying on them gets only what its sources allow. A document can also refuse
  to be embedded (`frame-ancestors`), which the page and the browser both
  honour — only the nearest ancestor is checked — and a page's `frame-src`
  decides which URLs it may frame, so a blocked frame is never fetched. A
  renderer-loaded document now applies its `<meta>` policy too (it did not
  before). `connect-src` keeps a document's script from reaching a destination
  it was not given: a blocked `fetch` never leaves the engine. `img-src` and
  `style-src` do the same for images (including `data:`) and external
  stylesheets; inline `<style>` and `style` attributes are not yet policed. The
  policy also follows a document into its own process, so an isolated frame is
  policed by its own header CSP rather than only by its `<meta>`, and its process
  asks the browser for nothing its policy refuses. A frame's console (policy
  refusals, script errors) now reaches the tab's console. See ADR 0010.
- Cross-site frames are isolated only when the embedder installs a frame
  loader, and the Swift shell now does (`sf_page_set_frame_isolation(true)` on
  the out-of-process page; the browser fetches the frame document through its
  broker). With it, the parent renderer never fetches or parses a frame
  document of another site: it reports the box, and a child renderer of the
  frame's site (its own sandboxed process, shared with tabs of that site) is
  composited by the browser. The in-process engine (`SF_RENDERER` unset) has no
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
- Renderer resource limits (memory/CPU/node caps enforced by the browser) are
  phase 5; the DOM node cap and step budget still live inside the renderer.
- Reference-counted JS memory (no GC) — long-running pages can grow unbounded
  within the node cap; cycles leak.
- Parsers are subsets; fuzzing is not yet wired (planned: HTML/CSS/JS/URL).
- No certificate pinning, HSTS, or mixed-content blocking yet.

## Fuzzing (planned)

Add `cargo-fuzz` targets for the HTML tokenizer/parser, CSS parser, JS parser,
and URL handling, with memory/resource limits, run in unprivileged environments.

## Reporting

Do not claim production security. Any security-relevant change must update this
file and add a regression test where feasible.