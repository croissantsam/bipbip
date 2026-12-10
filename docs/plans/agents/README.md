# Parallel agent briefs — steps 8 to 15

This folder splits the remaining work of `docs/plans/chrome-parity.md` into
streams that different agents can run **at the same time** without editing the
same file.

Read in this order: `AGENTS.md` (the contract), `docs/plans/chrome-parity.md`
(the plan), then **your** stream file.

## The streams

| Stream | Plan step | Owns (files only it edits) |
|---|---|---|
| `01-parser.md` | 8 (parser half) | `rust/crates/swiftforge-html/**`, `rust/crates/swiftforge-css/**`, `docs/standards/html.md`, `docs/standards/css.md` |
| `02-layout.md` | 8 (layout half), 14 (layout part) | `rust/crates/swiftforge-layout/**`, `rust/crates/swiftforge-display/**`, `docs/standards/layout.md`, new `rust/crates/swiftforge-page/tests/{scroll_containers,multicol,bidi,writing_modes,hyphenation}.rs` |
| `03-js.md` | 9, 14 (Intl part) | `rust/crates/swiftforge-js/**`, `docs/standards/js.md`, `scripts/run-test262.sh` |
| `04-graphics-media.md` | 10 | `rust/crates/swiftforge-render/**`, `swiftforge-webapi/src/dom/canvas.rs`, new `swiftforge-webapi/src/{dom/webgl,media}*`, new `swiftforge-page/tests/{webgl,canvas_text,media}.rs` |
| `05-network.md` | 13 | `rust/crates/swiftforge-net/**`, `rust/crates/swiftforge-browser/**`, `docs/standards/networking.md` |
| `06-storage.md` | 11 | new `swiftforge-webapi/src/{service_worker,cache_storage,opfs}.rs`, `rust/crates/swiftforge-origin/**`, new `swiftforge-webapi/tests/{service_worker,cache_storage,opfs}.rs`, new `swiftforge-page/tests/coop.rs` |
| `07-device.md` | 12 | new `swiftforge-webapi/src/{permissions,geolocation,notifications,clipboard,webrtc}*`, `swiftforge-page/src/permissions.rs`, `rust/crates/swiftforge-ffi/**` (this round), new `macos/Shell/PermissionPrompt.swift` |
| `08-a11y-shell.md` | 14 (a11y), 15 | new `swiftforge-page/src/a11y.rs`, `macos/SwiftForgeAppTests/**`, new `macos/Shell/*` files, new `swiftforge-page/tests/{a11y,devtools,print,reader_mode}.rs`, new `swiftforge-webapi/src/extensions*` |
| `09-bench.md` | — (fix a false pass) | `rust/crates/swiftforge-bench/**`, `docs/performance/speedometer-run.md` |

## Shared files and who touches them

These are **not** owned by any stream. Do not edit them; report the change a
lead must make:

- `docs/standards/compat.md`, `docs/standards/parity.md` (they summarize every
  stream), `AGENTS.md`, `README.md`, `docs/decisions/**`.
- `Cargo.toml` (workspace): a stream that needs a dependency adds **one** line,
  says so in its report, and checks the licence (`MIT OR Apache-2.0`).
- `rust/crates/swiftforge-ffi/**` belongs to `07-device` this round. Another
  stream that needs a new `sf_*` call stops and says so.
- `macos/Shell/BrowserViewController.swift` belongs to `08-a11y-shell`. Other
  streams add new Swift files only.

Two crates are **shared by design**: `swiftforge-webapi` and
`swiftforge-page`. In those two, a stream creates **new files only** (its own
`src/<feature>.rs` and its own `tests/<feature>.rs`), and never edits an
existing file there unless the table names it for that stream. That is why the
owner table lists `tests/` files one by one.

If you need a file another stream owns: **stop and write it in your report.**
Two agents on one file is worse than one agent waiting.

## Waves

- **Wave 1 (start now, no dependency):** `01-parser`, `03-js`, `09-bench`.
- **Wave 2 (needs the broker and the policy hooks):** `04-graphics-media`,
  `05-network`, `06-storage`.
- **Wave 3 (needs the FFI and the a11y tree):** `02-layout` (bidi needs `03`'s
  text work), `07-device`, `08-a11y-shell`.

A stream may start early if its first test does not need another stream.

## Rules every stream follows

1. **A test first, red.** The test name is already in the plan; write it, watch
   it fail, then make it pass through the normal engine path.
2. **No fake result.** No skipped workload, no site or suite special case, no
   number without a dated run.
3. **Your matrix row the same day.** Each stream owns the matrix file listed
   above; update the row with the test name.
4. **Files stay under 1000 lines.** Split by responsibility, never append.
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

`09-bench` first (it changes what "pass" means for every later run), then wave
1, then wave 2, then wave 3. A lead updates `compat.md` and `parity.md` after
each merged stream, from the reports.
