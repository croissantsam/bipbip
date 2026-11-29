# Task: Fix JS runtime "undefined is not a function" for framework bundles

You are working in the SwiftForge browser engine (Rust). Your job is the
JavaScript **runtime / built-ins** in crate `swiftforge-js`. Edit ONLY:
- `rust/crates/swiftforge-js/src/runtime.rs`
- `rust/crates/swiftforge-js/src/value.rs`
- `rust/crates/swiftforge-js/src/regex.rs`

Do NOT edit parser.rs, lexer.rs, ast.rs, or other crates. Other agents own those.

## Goal
Real, unmodified Speedometer 3.1 framework bundles fail at RUNTIME with
`TypeError: undefined is not a function` / `null is not a function`. These are
missing built-ins / methods / globals. Add them (general, standards-correct —
never special-case Speedometer or a URL).

## Failing suites to target (use SF_SPEEDO_ONLY)
`SF_SPEEDO_ONLY=TodoMVC-React-Complex-DOM cargo test -p swiftforge-bench --test speedometer_full -- --nocapture`
Suite names come from `/tmp/speedo/resources/tests.mjs`.

- TodoMVC-React-Complex-DOM: `app.bundle.js: TypeError: null is not a function`
- TodoMVC-React-Redux: `app.bundle.js: TypeError: undefined is not a function`
- TodoMVC-Preact-Complex-DOM: `app.js: TypeError: undefined is not a function`
- TodoMVC-Svelte-Complex-DOM: `app.js: TypeError: undefined is not a function`
- TodoMVC-Angular-Complex-DOM: prepare fails `undefined is not a function`
- Perf-Dashboard: `undefined is not a function`

## Method
- Run a failing suite; read the child-script error and the cited bundle offset.
- Identify the missing method/global (common gaps: `Object.entries/values/assign/
  create/defineProperty/getOwnPropertyDescriptor`, `Array.prototype.flat/flatMap/
  fill/find/findIndex/includes`, `String.prototype.startsWith/endsWith/includes/
  padStart/repeat/matchAll`, `Number.isInteger/isFinite/parseFloat`, `Math.*`,
  `Promise.allSettled/any`, `Symbol.iterator`, `Map`/`Set`/`WeakMap` methods,
  `queueMicrotask`, `requestIdleCallback`, `TextEncoder`, `crypto.randomUUID`,
  `structuredClone`, `Intl.*`, `Error.captureStackTrace`, etc.).
- Implement the missing pieces generally. Add unit tests in `swiftforge-js`.
- Re-run the targeted suite until the runtime TypeError is resolved or clearly
  moves to a different (DOM/parser) area owned by another agent.

## Done criteria
- `cargo test -p swiftforge-js` passes.
- The targeted suites get past the runtime `undefined is not a function` error
  (or the error is clearly relocated to DOM/parser — note that in the summary).
- Commit: `git add -A && git commit -m "runtime: add missing built-ins for frameworks"`.
- Write `RUNTIME_NOTES.md` summarizing what was added and which suites advanced.

Work autonomously. Run commands. Do not ask questions.