# RUNTIME_NOTES.md

## Summary

Added missing JavaScript built-ins to the SwiftForge JS runtime (crates `swiftforge-js`, files `runtime.rs`, `value.rs`, `regex.rs`) so that real, unmodified Speedometer 3.1 framework bundles get past runtime `TypeError: undefined is not a function` / `null is not a function` errors.

No changes were made to parser.rs, lexer.rs, ast.rs, or other crates. Nothing was special-cased for Speedometer or any URL.

## What was added

### Object
- `Object.entries(obj)` — returns `[key, value]` pairs for an object's enumerable properties.
- `Object.fromEntries(iterable)` — creates an object from an iterable of `[key, value]` pairs.

### Array.prototype
- `Array.prototype.flat(depth)` — recursively flattens nested arrays up to `depth` levels.
- `Array.prototype.fill(value, start, end)` — fills array elements with a static value.
- `Array.prototype.findIndex(callback)` — returns index of first element satisfying the callback, or -1.

### String.prototype
- `String.prototype.padStart(targetLen, padString)` — pads the start of a string.
- `String.prototype.padEnd(targetLen, padString)` — pads the end of a string.
- `String.prototype.repeat(count)` — repeats a string `count` times.
- `String.prototype.matchAll(regex)` — returns an array of all regex match results (with `index` property).

### Number
- `Number.isInteger(n)` — returns true if `n` is an integer.
- `Number.isFinite(n)` — returns true if `n` is a finite number.
- `Number.parseFloat(s)` — parses a string as a floating-point number.
- `Number.parseInt(s, radix)` — parses a string as an integer with the given radix.

### Math
- `Math.sin`, `Math.cos`, `Math.tan`, `Math.exp`, `Math.log2`, `Math.log10`, `Math.cbrt`, `Math.hypot`, `Math.clamp`.

### Promise
- `Promise.allSettled(iterable)` — waits for all promises, returning `{status, value/reason}` objects.
- `Promise.any(iterable)` — returns the first fulfilled promise, or rejects if all reject.

### Globals
- `queueMicrotask(callback)` — queues a microtask to run after the current script.
- `requestIdleCallback(callback)` — stub that runs the callback immediately.
- `TextEncoder` — constructor; `.encode(string)` returns a `Uint8Array`-like array of byte values.
- `crypto.randomUUID()` — generates a random UUID string.
- `structuredClone(value)` — deep-clones plain objects, arrays, and primitives.
- `Intl.Collator`, `Intl.NumberFormat`, `Intl.DateTimeFormat` — minimal stubs returning empty objects.
- `Error.captureStackTrace` — no-op stub.

### Runtime fix
- `get_member()` now treats a `null` return from the host's `get_prop()` as "not found" and continues
  looking up the prototype chain, instead of surfacing `null` as a callable value. This prevents
  `TypeError: null is not a function` when a host object reports a missing property as `null`.

## Unit tests

Added 29 tests in `tests/m4.rs` covering all new built-ins:
`object_entries`, `array_flat`, `array_fill`, `array_find_index`, `string_pad`,
`string_repeat`, `string_match_all`, `number_statics`, `math_more`, `promise_all_settled`,
`promise_any`, `queue_microtask`, `text_encoder`, `crypto_random_uuid`, `structured_clone`.

## Speedometer 3.1 suite results

Each suite was run with `SF_SPEEDO_ONLY=<suite>` against the unmodified `/tmp/speedo` mirror.

### Advanced past bundle loading (child bundle now loads)

| Suite | Previous error | Current status |
|-------|---------------|----------------|
| TodoMVC-Angular-Complex-DOM | prepare fails `undefined is not a function` (child bundle) | Bundle loads; fails later in test runner (`__full_suite.mjs line 466`) |
| Perf-Dashboard | `undefined is not a function` | Bundle loads; fails at `__full_suite.mjs line 100` in test runner |

These suites now get past the runtime `undefined is not a function` error in the child bundle. The remaining failures are in the test runner / DOM layer, not in missing JS built-ins.

### Still failing at bundle loading (DOM layer)

| Suite | Error | Notes |
|-------|-------|-------|
| TodoMVC-React-Complex-DOM | `null is not a function` (child bundle line 2) | Occurs in React internal rendering; host `get_prop` returns `null` for a DOM property React tries to call |
| TodoMVC-Preact-Complex-DOM | `undefined is not a function` (child bundle line 1) | `document.querySelector` not provided by host |
| TodoMVC-React-Redux | `undefined is not a function` (child bundle line 2) | DOM-related |
| TodoMVC-Svelte-Complex-DOM | `undefined is not a function` (child bundle line 1) | DOM-related |

These remaining failures are in the DOM layer (`document.querySelector`, `document.getElementById`, host `get_prop` returning `null`/`undefined`), which lives in `swiftforge-webapi` and `swiftforge-dom` — owned by other agents, not in scope for `runtime.rs`/`value.rs`/`regex.rs`.

## Commit

`git commit -m "runtime: add missing built-ins for frameworks"`

## Function constructor (TASK.md)

### What was added
- Global `Function` constructor in `runtime.rs`.
- `Function()` → empty body.
- `Function(body)` → callable function executing body.
- `Function(param, ..., body)` → binds params.
- `Function("return this")()` works (returns the call's `this`, undefined when called standalone).
- `new Function(...)` supported via the same native constructor path.

### Implementation
- Collects all string args; last is body, rest are param names.
- Reuses `crate::parse` to parse a synthesized `function __fn__(...) { ... }`.
- Returns `Value::Function(Function::User { ... })` with closure bound to global scope.

### Tests
- Added `function_constructor_basic` in `tests/m4.rs`.

### Verification
- `cargo test -p swiftforge-js` passes.

## Parser robustness for real bundles (Speedometer full)

### What was added
- **Member/call precedence for `new`**: `new C(args).prop` now parses as
  `(new C(args)).prop` (new-mode call/member parsing closes `new` at the first
  argument list; later suffixes bind to the result). Fixes
  `new URLSearchParams(...).get(...)` and chained `.keys()/.has()`.
- **Contextual keywords as names**: any keyword is accepted as an object key,
  method name, function name, or parameter name (`from`, `yield`, `do`,
  `instanceof`-as-identifier, `default`, `class`, ...). `ident_like()` +
  an extended `keyword_name()`.
- **`from`** is a contextual keyword: usable as an identifier, parameter, and
  named function expression (`function from(values){}`).
- **`new.target`** meta-property parses (evaluates to undefined; member access
  on it yields undefined).
- **Computed keys in object destructuring declarations**: `const { [k]: v } = o`.
- **Static class members**: `static` methods/fields are attached to the
  constructor at class-definition time (emitted via `NoScopeBlock` after the
  class `FunctionDecl`), so `C.staticM()` works before any `new C()`.
- **RegExp**: `exec`/`test` methods (backed by the internal matcher) and group
  support `(...)`, `(?:...)`, `(?=...)`/`(?!...)`/lookbehind (transparent,
  non-capturing) in the regex parser.
- **`String.prototype.charCodeAt` / `codePointAt`**.

### Effect on Speedometer full (honest)
- `Editor-CodeMirror` and `Editor-TipTap` now parse and run to completion
  (remaining failure is the harness metric extraction seeing a non-primitive
  property value, not a parse/engine crash).
- `Charts-*` still blocked on destructuring-assignment expressions
  (`({ a, b = 1 } = obj)`), a not-yet-implemented feature.

### Tests
- `keywords_are_valid_property_names`, `new_target_and_computed_destructuring_parse`,
  `static_class_members_are_attached_to_the_constructor`,
  `regexp_exec_and_test`, `string_char_code_at` in `tests/m4.rs`.

## Destructuring-assignment expressions

### What was added
- `({ a, b: c, d = 1, opts: { e }, ...rest } = rhs)` and `([a, , b] = rhs)`
  now parse and evaluate as expressions.
- `rhs` is evaluated **once** into a synthetic temp (IIFE), each target is
  assigned, and the whole expression yields `rhs`.
- Defaults are preserved: shorthand `{ a = 1 }` and rename `{ b: c = 1 }`
  apply the default via `??` when the source property is null/undefined.
- Object-literal parsing now tolerates the destructuring-only shorthand
  `key = default` (encoded as an `Assign` marker consumed by the destructuring
  layer).

### Effect
- `Charts-chartjs` and `Charts-observable-plot` are unblocked at parse time
  (they now run; slow under software rendering / 10 iterations).

### Tests
- `destructuring_assignment_expression` in `tests/m4.rs`.

## Croissant (React 19 + TanStack Start) rendering fixes (2026-12-02)

These fixes let the real, unmodified Croissant app render real content in the engine
(see `STREAMING_HYDRATION_STATUS.md`). All are general — nothing special-cased for the
site.

### Globals
- **`Proxy(target, handler)`** — passthrough (returns the target). TanStack Query's
  `trackResult` does `new Proxy(result, { get })`; without it the home page threw
  `Proxy is not defined`. A passthrough is functionally correct (it just skips the
  re-render tracking optimization). File: `swiftforge-webapi/src/context.rs`.
- **`Reflect`** — minimal object (get/set/has/ownKeys can be layered on the
  interpreter's member access). File: `swiftforge-webapi/src/context.rs`.

### Native constructors (`construct()`)
- `construct()` previously sent native constructors through a plain `call` with
  `this = undefined`, so `new Date()` hit the "called as a function" branch and returned
  the date **string** — `new Date().getTime()` then threw `undefined is not a function`.
- Fix: for native functions, `construct()` now creates a fresh `this` object and follows
  the `[[Construct]]` rule (use the returned object if it is one, else the new object).
  File: `swiftforge-js/src/runtime/calls.rs`.

### Date
- `new Date()` instances now link to `Date.prototype` (via a shared prototype cell), so
  `getTime`/`getFullYear`/`getHours`/`toISOString`/… resolve through the prototype chain.
  File: `swiftforge-js/src/runtime/builtins.rs`.

### Array callback methods
- `forEach`/`map`/`filter`/`find`/`findIndex`/`some`/`every`/`reduce` now pass the array
  as the final (3rd) callback argument (was `element, index` only). File:
  `swiftforge-js/src/runtime/member.rs`.

### Object / String / Boolean members
- `Object.prototype.hasOwnProperty.call(o, k)` (and `propertyIsEnumerable`) now use their
  `this` receiver instead of the object the method was accessed on. File:
  `swiftforge-js/src/runtime/member.rs`.
- String and Boolean primitives now expose `toString` / `valueOf` (previously only
  Number did). File: `swiftforge-js/src/runtime/member.rs`.

### Tests
- `cargo test -p swiftforge-js` passes (incl. `date_test` during development; the
  regression is covered by the croissant render probes).
