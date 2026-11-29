# Task: Implement the `Function` constructor (runtime gap)

You are working in the SwiftForge browser engine (Rust). Your job is the
JavaScript runtime in crate `swiftforge-js`. Edit ONLY:
- `rust/crates/swiftforge-js/src/runtime.rs`
- `rust/crates/swiftforge-js/src/value.rs`

Do NOT edit parser/lexer/ast or other crates. Other sessions own those.

## Goal
NewsSite-Next/Nuxt polyfills fail with `ReferenceError: Function is not defined`. Implement the
global `Function` constructor so that `Function(body)` and `Function(param, ..., body)` create a
callable function, and `Function("return this")()` works. This is the single blocker for those
two suites.

## Method
- Inspect how `Value::Function`, `Function::Native`, and `Function::User` are defined in value.rs.
- Find how a user function's params/body/AST are stored and invoked (search `Function::User`).
- Implement `Function` as a native constructor that:
  - Collects all string args; the last is the body, the rest are param names.
  - Parses the body into a function (reuse the parser via `crate::parse`).
  - Returns a `Value::Function` that, when called, executes that body in the caller's/global scope
    with the given arguments bound to the params.
  - Handle `Function()` (no args) → empty body.
  - Handle `new Function(...)` (constructor call with `this`).
- Add unit tests in swiftforge-js (m4 or js) covering `Function("return 42")() === 42` and
  `Function("a","b","return a+b")(1,2) === 3`.
- Verify with `SF_SPEEDO_ONLY=NewsSite-Next cargo test -p swiftforge-bench --test speedometer_full -- --nocapture`
  (should advance past `Function is not defined`).

## Done criteria
- `cargo test -p swiftforge-js` passes.
- NewsSite-Next/Nuxt no longer report `Function is not defined`.
- Commit: `git add -A && git commit -m "runtime: implement Function constructor"`.
- Write `RUNTIME_NOTES.md` (append) summarizing.

Work autonomously. Run commands. Do not ask questions.