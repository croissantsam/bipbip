# Parallel agent briefs — steps 8 to 15

This folder splits the remaining work of `docs/plans/chrome-parity.md` into
streams that different agents can run **at the same time** without editing the
same file.

Read in this order: `AGENTS.md` (the contract), `docs/plans/chrome-parity.md`
(the plan), then **your** stream file. Each brief carries a `Status on
2026-12-10` section — what is already done, with test names — and a `Work, in
this order` list of what is left. Start from the status, not from the mission.

## The streams

| Stream | Plan step | Owns (files only it edits) | State on 2026-12-10 |
|---|---|---|---|
| `01-parser.md` | 8 (parser half) | `rust/crates/swiftforge-html/**`, `rust/crates/swiftforge-css/**`, `docs/standards/html.md`, `docs/standards/css.md` | done, except `@container` on a live page |
| `02-layout.md` | 8 (layout half), 14 (layout part) | `rust/crates/swiftforge-layout/**`, `rust/crates/swiftforge-display/**`, `swiftforge-page/src/interactive.rs`, `docs/standards/layout.md` | scroll containers and multicol done; bidi, vertical, hyphenation left |
| `03-js.md` | 9, 14 (Intl part) | `rust/crates/swiftforge-js/**`, `docs/standards/js.md`, `scripts/run-test262.sh` | shared memory, Wasm, bytecode, Intl done; test262 23.5 % (2026-12-11), no JIT |
| `04-graphics-media.md` | 10 | `rust/crates/swiftforge-render/**`, `rust/crates/swiftforge-canvas/**`, `rust/crates/swiftforge-webaudio/**`, `rust/crates/swiftforge-media/**`, `rust/crates/swiftforge-media-codec/**` | WebP, AVIF, Web Audio, canvas text and gradients done; WebGL and video left. The families moved to their own crates (ADR 0051) |
| `05-network.md` | 13 | `rust/crates/swiftforge-net/**`, `rust/crates/swiftforge-browser/**`, `docs/standards/networking.md` | HTTP/2 with connection reuse, cache, charsets, SSE, HTTP/3 and the WebSocket transport done; streaming bodies and the `new WebSocket` binding left |
| `06-storage.md` | 11 | `swiftforge-webapi/src/{service_worker,cache_storage,opfs}.rs`, `swiftforge-webapi/src/context/install*`, `rust/crates/swiftforge-origin/**` | registrations, Cache Storage, OPFS, quota done; a worker that runs and intercepts is left |
| `07-device.md` | 12 | `swiftforge-webapi/src/{permissions,geolocation,notifications,clipboard,webrtc}*`, `swiftforge-page/src/permissions.rs`, `rust/crates/swiftforge-ffi/**`, `macos/Shell/PermissionPrompt.swift` | in-process prompt done; the renderer prompt, fullscreen, WebRTC left |
| `08-a11y-shell.md` | 14 (a11y), 15 | `swiftforge-page/src/{a11y,find,print}.rs`, `swiftforge-page/tests/{a11y,devtools,print,reader_mode,find_in_page,zoom}.rs`, `swiftforge-webapi/src/extensions*`, `macos/SwiftForgeAppTests/**`, `macos/Shell/**` | tree, VoiceOver model, find bar, print (many pages), history and downloads sheets done; dev tools console, extensions and sync are left |

`09-bench.md` was **removed on 2026-12-10**: its work is finished (the pass rule
is fixed, a fifth dated run is recorded in `docs/performance/speedometer-run.md`,
and each failure names the gap behind it). A brief is deleted when its work list
is empty; its matrix rows and its test names stay in `docs/standards/`.

## What is done in this repository, one line each

Two rounds of agents ran on 2026-12-10. The second round finished: the parser's
new pseudo-elements, `:scope`/`:target`, `@font-face` parsing and the contrast
media features; multi-column layout and wheel routing; the bytecode tier's calls
and member access; canvas text, gradients and a real `toDataURL`; the
`swiftforge-browser` split and HTTP/2 connection reuse; the `install.rs` split
and COOP/COEP isolation; the permission prompt for a **renderer** page end to
end; the history and downloads sheets, multi-page print and an accessibility
tree that follows the scroll; and a fifth Speedometer run.

Each of those is written as a test name in its brief's status table and in the
matching matrix under `docs/standards/`. The three C calls the shell needed
(`sf_page_accessibility_json`, `sf_page_find_json`, `sf_page_download`) and the
splits of `swiftforge-ffi/src/lib.rs`, `swiftforge-browser/src/lib.rs` and
`swiftforge-webapi/src/context/install.rs` came with them, and the last eight
files over the limit have since been split by responsibility:
`swiftforge-page/src/interactive.rs` (419 + `interactive/*.rs`),
`swiftforge-renderer/src/lib.rs` (502 + `renderer/*.rs`),
`swiftforge-webapi/src/context/context_impl.rs` (254 + `context_impl/*.rs`),
`swiftforge-webapi/src/dom/handle.rs` (103 + `dom/handle/*.rs`),
`swiftforge-webapi/src/media.rs` (80 + `media/graph.rs`, `bind.rs`, `nodes.rs`; the family is `swiftforge-webaudio` since ADR 0051),
`swiftforge-canvas/src/lib.rs` (209 + `context.rs`, `webgl/*.rs`),
`swiftforge-render/src/software.rs` (222 + `software/*.rs`) and
`swiftforge-js/src/runtime/gc.rs` (405 + `runtime/gc/*.rs`) plus
`runtime/generator.rs` (154 + `runtime/generator/*.rs`). No file under any
`src/` is over the limit now; a new file must stay inside it (AGENTS.md rule 6,
`docs/engineering/rust-guidelines.md`).

## Round of 2026-12-11

Four streams ran in parallel worktrees from `a0c8795` (the last commit that
builds; the later tip does not compile). Each one is a branch, merged into
`parity-integration`, with its own tests and its matrix row:

- `parity-grid` — `grid-template-areas`/`grid-area`, explicit rows and
  `minmax()` (`grid_areas.rs`, `grid_rows.rs`, `grid_minmax.rs`);
  `docs/standards/layout.md`.
- `parity-html` — the standard's character-reference table and
  `parse_fragment_in_context` (`char_refs.rs`, `fragment.rs`);
  `docs/standards/html.md`.
- `parity-canvas` — `createPattern` and a radial gradient's inner radius
  (`canvas_context.rs`, `page/tests/canvas.rs`); `compat.md` row text was sent
  to the lead.
- `parity-device` — a granted notification on a renderer page reaches the
  browser once (`rendered_notification.rs`); `compat.md` gap row removed.

The lead updated `compat.md` and `parity.md` from the four reports. No stream
touched a shared file.

## Shared files and who touches them

These are **not** owned by any stream. Do not edit them; report the change a
lead must make:

- `docs/standards/compat.md`, `docs/standards/parity.md` (they summarize every
  stream), `AGENTS.md`, `README.md`, `docs/decisions/**`, `docs/security/**`.
- `Cargo.toml` (workspace): a stream that needs a dependency adds **one** line,
  says so in its report, and checks the licence (`MIT OR Apache-2.0`).
- `rust/crates/swiftforge-ffi/**` belongs to `07-device`. Another stream that
  needs a new `sf_*` call stops and says so. On 2026-12-10 the lead split
  `lib.rs` and added three calls; the header is regenerated by
  `./scripts/build-engine.sh`.
- `macos/Shell/BrowserViewController.swift` belongs to `08-a11y-shell`. Other
  streams add new Swift files only.

Two crates are **shared by design**: `swiftforge-webapi` and `swiftforge-page`.
In those two, a stream creates **new files only** (its own `src/<feature>.rs`
and its own `tests/<feature>.rs`), and never edits an existing file there unless
the table names it for that stream.

If you need a file another stream owns: **stop and write it in your report.**
Two agents on one file is worse than one agent waiting.

## Waves

The three original waves are done. What is left is **not** parallel-safe as a
whole: several items wait on a file that must be split first.

- **Ready now, no dependency:** `01-parser` (item 1 needs layout, see below),
  `04` canvas text, `05` connection reuse, `09` the fresh run.
- **Needs a split first:** `07` item 1 and `06` item 1 both go through
  `swiftforge-browser/src/lib.rs` (2238 lines) and
  `swiftforge-webapi/src/context/install.rs` (2029 lines); `05` owns the first
  split, the lead the second. `05`'s split comes before either stream starts.
- **Needs a decision first:** `04` item 3 (video codec), `06` item 4
  (`IndexedDB`), `08` item 4 (content-script world), `08` item 6 (sync),
  `02` items 3 (who owns `swiftforge-text`).
- **Needs the text shaper:** `02` bidi, vertical writing and hyphenation.

A stream may start early if its first test does not need another stream.

## Rules every stream follows

1. **A test first, red.** The test name is already in the brief; write it, watch
   it fail, then make it pass through the normal engine path.
2. **No fake result.** No skipped workload, no site or suite special case, no
   number without a dated run.
3. **Your matrix row the same day.** Each stream owns the matrix file listed
   above; update the row with the test name.
4. **Files stay inside the file limit** (`docs/engineering/rust-guidelines.md`).
   Split by responsibility, never append.
5. **No repo-wide format.** The tree is not `rustfmt`-clean; touch only your
   lines.
6. **Keep the layers.** Engine in Rust, UI in Swift, `sf_*` as the only bridge.

## What to report back

```
stream: <file name>
tests added: <name> — pass/fail
gates run: <command> — result
matrix row updated: <file> — yes/no
files touched: <paths>
blocked on: <file or stream, or "nothing">
```

## Merge order

The pass rule from `09-bench` was merged first (it changes what "pass" means for
every later run), then waves 1 and 2, then wave 3, then the second round of
2026-12-10. A lead updates `compat.md` and `parity.md` after each merged stream,
from the reports. A brief is rewritten when its status
changes; an item that is done is moved into the status table with its test name,
and the work list drops it.
