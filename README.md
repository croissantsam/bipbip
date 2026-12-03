# SwiftForge

An independent browser engine and native macOS browser, built from scratch.
No WebKit, Chromium, Gecko, or any other embedded browser engine is used.

- **Engine:** Rust (`rust/crates/*`)
- **Shell:** Swift / AppKit (`macos/`)
- **GPU (future):** Metal

Status: **M10 — Usability & security (M6–M10 complete).** M6 compatibility
matrix, M7 reproducible benchmark harness (Speedometer gated on compat, no faked
scores), M8 rule-index optimization, M9 inline cache + profiling, M10 session
history, bookmarks, resource-limit hardening, threat model, and a11y foundations.
Single-process research browser — not yet secure for untrusted browsing.

Recent: the engine now renders the real **Croissant** app (React 19 + TanStack Start)
— home, contact, explore and stack pages paint real content (see
`STREAMING_HYDRATION_STATUS.md`).

## Prior: M5 — Modern CSS. Custom properties + `var()`, flexbox (row/column),
`@media` (min/max-width) evaluated against the viewport, structural pseudo-classes
(`:root`/`:first-child`/`:last-child`), and `display:none`. Cascade hardens custom
property inheritance and var resolution. Flex is single-line; dynamic pseudo-classes
and grid are next.

## Prior: M4 — Modern JavaScript. Promises with a microtask queue, async/await
(async runs synchronously; await of fulfilled values), ES modules (import/export),
arrow functions, template literals, and built-ins (Math, JSON.stringify,
Object.keys, array push/pop/join). Navigation loads `<script type=module>` and
registers sources for imports. No JIT or real async suspension yet; correctness
first.

## Prior: M3 — Real navigation. HTTP/HTTPS loading via a pluggable `Fetcher`
(offline mock for tests, ureq+rustls for production), with redirects, headers,
content types, basic cookies and `max-age` cache. `navigate` fetches a document
and its subresources (stylesheets, scripts, images), resolves relative URLs, runs
scripts, and renders. TLS is always validated. Still single-process, no CSP or
site isolation.

## Requirements

- macOS 14+ on Apple Silicon (Intel builds are possible via `ARCH=x86_64`)
- Xcode 27+ (AppKit, `xcodebuild`)
- Rust stable (1.80+) with the `aarch64-apple-darwin` target
- `cbindgen` (`cargo install cbindgen --locked`)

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
`SwiftForge.app/Contents/Resources`, the binary the shell runs when the
out-of-process engine is selected (ADR 0010):

```sh
# render out of process: the page's engine runs in its own process
SF_RENDERER=1 ./scripts/build-app.sh --run
```

Without `SF_RENDERER=1` the shell uses the in-process engine. `open` does not
forward environment variables, so `build-app.sh --run` executes the bundle's
binary directly when the flag is set. `SF_RENDERER_BIN=/path/to/swiftforge-renderer`
overrides where the renderer is found.

## Test

```sh
cargo test --workspace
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
- `swiftforge-js` — JavaScript lexer, parser, AST, tree-walking interpreter.
- `swiftforge-webapi` — DOM bindings, events, timers, console, event loop.
- `swiftforge-net` — HTTP/HTTPS fetcher (trait + mock + ureq), redirects, cookies, cache.
- `swiftforge-origin` — origin/site identity and normalization (cookies, storage, policy).
- `swiftforge-ipc` — browser ↔ renderer message protocol, framing, in-process and pipe transports.
- `swiftforge-browser` — browser-side renderer session: spawn, frames, crash detection, reload.
- `swiftforge-renderer` — the renderer process binary (engine behind the IPC protocol).
- `swiftforge-bench` — microbenchmark placeholder.

## License

MIT OR Apache-2.0.