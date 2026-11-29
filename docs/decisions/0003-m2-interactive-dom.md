# ADR 0003 — M2 interactive DOM

Status: Accepted
Date: 2026-11-28

## Context

M1 rendered static documents. M2 requires interaction: a JavaScript runtime,
DOM bindings, events, input, mutation, and timers — with the page re-rendering
after mutations, all through the normal engine path.

## Decision

- **`swiftforge-js`**: a self-built JS engine. Lexer -> Pratt parser -> AST ->
  tree-walking interpreter. Value model with objects/arrays/functions,
  environments/closures, `this`, `new`, control flow, and a host `Context`
  trait for embedder callbacks. Call-depth guard prevents runaway recursion.
- **`swiftforge-webapi`**: DOM bindings (nodes are tagged JS objects carrying a
  `NodeId`), `document`/element methods, `classList`, bubbling event dispatch,
  a virtual-clock timer queue, and `console`. Implements the JS `Context`.
- **`swiftforge-page::InteractivePage`**: owns the shared DOM (`Rc<RefCell>`),
  the web context, and the interpreter. Runs inline `<script>` on load, exposes
  `run_script`, `dispatch`, and `render` (recomputes style/layout/paint after
  mutation). The one-shot `load_html` remains for static use.
- **FFI**: `sf_page_load_file/url` now build an `InteractivePage` and run
  scripts; added `sf_page_eval`, `sf_page_eval_number`, and
  `sf_page_dispatch_event` (re-render after). Resize re-renders.
- **Shell**: loads `m2-interactive.html`; a click gesture dispatches a real
  `click` to the counter button, demonstrating event -> DOM mutation -> re-render.

## Consequences

- Pages can run real workload-style JS (counters, DOM building, timers) and the
  output is rendered by the same pipeline. Verified by a headless snapshot in
  M1 and by FFI tests that click a button and observe DOM text change.
- JS is an interpreter (no JIT/GC tiers yet); correctness and the host binding
  come first per the milestone rules.
- `window` is not yet a defined global (use bare globals); noted as a gap.
- 64 workspace tests pass; app builds, launches, and handles clicks.

## Verification

- `cargo test --workspace` -> 64 tests pass (JS, webapi, ffi interactive).
- FFI test dispatches a click to the counter button and confirms re-render.
- `xcodebuild` succeeds; app launches with the interactive fixture.