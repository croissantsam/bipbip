# SwiftForge

An independent browser engine and native macOS browser, built from scratch.
No WebKit, Chromium, Gecko, or any other embedded browser engine is used.

- **Engine:** Rust (`rust/crates/*`)
- **Shell:** Swift / SwiftUI chrome over an AppKit page surface (`macos/`)
- **GPU (future):** Metal

Status: **M0–M10 complete, plus a sizeable post-M10 body of work.** The engine
parses HTML, resolves CSS (cascade, custom properties, flex, grid, tables,
sticky/absolute positioning, borders/shadows/outlines, `::before`/`::after`,
`@media`, `@keyframes`), runs a tree-walking JavaScript interpreter with ES
modules, promises and async/await and a reference-counting cycle collector
(ADR 0042), loads HTTP/HTTPS with cookies and gzip,
decodes PNG/JPEG/GIF plus SVG, and paints a software RGBA frame with platform
text metrics (ADR 0011). M6 compatibility probes, the M7 reproducible
Speedometer harness (compatibility-gated, no faked scores), the M8 rule-index
optimization, M9 inline cache + profiler, and M10 session history, bookmarks,
resource-limit hardening, threat model and a11y foundations are in place.

Security: the engine runs out of process, one renderer per site (ADR 0010), with
a macOS seatbelt sandbox, brokered subresources and `fetch`, and a subset of
SOP/CORS/CSP, mixed-content blocking, referrer policy and storage quotas, and
per-renderer node, memory and CPU limits the browser enforces. It is still
**not** safe for untrusted browsing: permissions and the full same-origin
policy are open (see `docs/security/threat-model.md`).

Recent: the engine renders the real **Croissant** app (React 19 + TanStack
Start) — home, contact, explore and stack pages paint real content (see
`STREAMING_HYDRATION_STATUS.md`) — and 14 of the 20 Speedometer 3.1 suites
answer OK; 6 fail on an uncaught page error of their own (see
`docs/performance/speedometer-run.md`). No full Speedometer score is claimed.

The capability matrices are kept in step with the code:
`docs/standards/css.md`, `js.md`, `layout.md`, `html.md`, `networking.md`,
`compat.md`, `accessibility.md`.

## Working on the code

Read `AGENTS.md` first: the rules and the everyday commands. The crate map, the
testing rules and the workflow are in `docs/engineering/`. `docs/README.md`
indexes the documentation.

## Requirements

- macOS 14+ on Apple Silicon (Intel builds are possible via `ARCH=x86_64`)
- Xcode 27+ (AppKit, `xcodebuild`)
- Rust stable (1.80+) with the `aarch64-apple-darwin` target
- `cbindgen` (`cargo install cbindgen --locked`)
- `cmake` on `PATH`: the AVIF decoder (`avif-decode` → `aom-decode` →
  `libaom-sys`) builds libaom from source. The AVIF crates are pinned
  (`rust/crates/swiftforge-render/Cargo.toml`) to keep the 1.80 minimum; newer
  releases need Rust 1.91 or 1.98.

## Build & run

```sh
# 1. Build the Rust engine static lib + C header
./scripts/build-engine.sh

# 2. Build the macOS app
./scripts/build-app.sh

# 3. Build engine + app and launch
./scripts/run.sh
```

The engine build writes `rust/target/swiftforge/libswiftforge_ffi.a` and
`swiftforge_ffi.h`. The Xcode project links the static library and uses the
generated header via a bridging header.

`build-app.sh` also copies `swiftforge-renderer` into
`SwiftForge.app/Contents/Resources`, the binary the shell runs for every page
(ADR 0010):

```sh
# build, then run the bundle's binary with this shell's environment
SF_RENDERER=1 ./scripts/build-app.sh --run
```

`open` does not forward environment variables, so `build-app.sh --run`
executes the bundle's binary directly when a variable below is set.

## Environment overrides

The shell reads these at launch; without them nothing changes.

| Variable | Effect |
| --- | --- |
| `SF_RENDERER=in-process` | Debug/test builds only: render in the shell process instead of spawning a renderer. A Release binary ignores it, and loads fail when no renderer starts. |
| `SF_RENDERER_BIN=/path/to/swiftforge-renderer` | Where the renderer binary is found, before the bundle and the executable's directory. |
| `SF_HOME=<url>` | The document a new tab opens instead of the built-in home page. |
| `SF_DOH=https://dns.example/dns-query` | Resolve every name through this DNS over HTTPS endpoint. Off unless set; a value that is not a usable endpoint is logged and ignored. |
| `SF_DOH_ROOT=<path>` | Trust this DER certificate for the DoH endpoint (a private resolver). |
| `SF_DUMP=1` | After each frame, write `viewport`, `display_items`, `nodes`, `title` and the text runs to `/tmp/sf_dump.txt`. |
| `SF_SMOKE=<path>` | Write what the surface shows after the first load (`overlay`, `nodes`, `message`) to that path, then quit. Used by `scripts/smoke-release.sh`. |

## Test

```sh
cargo test --workspace
```

This is green by default. The Speedometer tests
(`swiftforge-bench/tests/speedometer_es5.rs`, `speedometer_full.rs`) print a
`SKIP` notice and pass when the official suite mirror is not present; mirror
Speedometer 3.1 into `/tmp/speedo` to run them.

The macOS unit tests run with `xcodebuild test` (scheme `SwiftForge`). The
Release binary's fail-closed promise has its own smoke check:

```sh
# Release binary, SF_RENDERER=in-process, no renderer: must show the error
# overlay and parse nothing in the shell process
./scripts/smoke-release.sh
```

## Layout

See `docs/architecture/overview.md`. Major design decisions are recorded in
`docs/decisions/`.

### Crates

- `swiftforge-core` — browser/page lifecycle.
- `swiftforge-ffi` — C ABI boundary (create/destroy, load file/URL, viewport, pixels).
- `swiftforge-dom` — arena DOM.
- `swiftforge-html` — HTML tokenizer + tree builder.
- `swiftforge-css` — CSS tokenizer/parser, selectors, cascade.
- `swiftforge-text` — shaping/measurement abstraction (deterministic built-in).
- `swiftforge-layout` — block-flow layout with text wrapping.
- `swiftforge-display` — display list.
- `swiftforge-render` — software rasterizer (RGBA canvas).
- `swiftforge-page` — end-to-end pipeline (`load_html`, `InteractivePage`, `navigate`).
- `swiftforge-product` — browser product features built on the page API: zoom, find in page, print to PDF, reader mode, devtools DOM snapshot (ADR 0044).
- `swiftforge-js` — JavaScript lexer, parser, AST, tree-walking interpreter.
- `swiftforge-js-bigint` — arbitrary-precision integers behind `BigInt`.
- `swiftforge-webapi` — DOM bindings, events, timers, console, event loop.
- `swiftforge-net` — HTTP/HTTPS fetcher (trait + mock + ureq), redirects, cookies, cache.
- `swiftforge-origin` — origin/site identity and normalization (cookies, storage, policy).
- `swiftforge-ipc` — browser ↔ renderer message protocol, framing, in-process and pipe transports.
- `swiftforge-browser` — browser-side renderer session: spawn, frames, crash detection, reload.
- `swiftforge-renderer` — the renderer process binary (engine behind the IPC protocol).
- `swiftforge-oracle` — differential raster oracle (tiny-skia) for painted shapes.
- `swiftforge-bench` — microbenchmarks, Speedometer harness, real-site probes.
- `swiftforge-test-support` — capability probes shared by the compatibility tests.

## License

MIT OR Apache-2.0.