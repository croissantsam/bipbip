# ADR 0005 — M4 modern JavaScript

Status: Accepted
Date: 2026-11-28

## Context

M2/M3 ran classic scripts. M4 requires modern JS for real workloads: promises,
async/await, ES modules, arrow functions, template literals, and key built-ins —
with conformance tests, and without a JIT (correctness first).

## Decision

- **Promises + microtask queue** in the interpreter: a `Value::Promise` with
  pending/fulfilled/rejected state and reaction lists. `.then`/`.catch` register
  reactions that settle a chained promise; a microtask queue is drained when the
  call stack empties (end of `run`, and after each timer callback). `run`
  re-reads a trailing pure expression so callers observe post-microtask state.
- **async/await (M4 model)**: async functions run synchronously and return a
  promise; `await` of a fulfilled promise yields its value, rejected throws,
  pending yields undefined (no real suspension). This is deterministic and
  documented as a limitation — a suspending VM is a later milestone.
- **Arrow functions, template literals** (`${...}` with nested-brace capture),
  and `async` arrows/functions.
- **ES modules (subset)**: `import`/`export` (default, named, namespace,
  side-effect). The host resolves specifiers via `Context::get_module_source`;
  the page registers fetched modules by absolute URL. Relative-specifier
  resolution and recursive dependency fetching are documented gaps.
- **Built-ins**: `Promise` (+resolve/reject), `Math` (floor/ceil/round/max/min/
  PI), `JSON.stringify`, `Object.keys`, array `push`/`pop`/`join`.
- **Navigation** loads `<script type=module>` (external/inline) and registers
  sources for import resolution.

## Consequences

- Real framework-style JS (promise chains, async, modules, arrows) executes and
  mutates the DOM, verified by tests. 92 workspace tests pass.
- No JIT, no real async suspension, no tracing GC — correctness and the host
  binding come first per the milestone rules. Conformance is a subset, documented
  in docs/standards/js.md.
- Module specifiers are absolute-URL keyed; relative imports across separately
  fetched files are a known gap.

## Verification

- `cargo test --workspace` -> 92 tests (js m4: promises/async/modules/builtins;
  page modules navigation).
- Engine + app build; header unchanged (no FFI signature changes).