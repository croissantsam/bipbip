# JavaScript support matrix (M2)

"Supported" means there is a test in `swiftforge-js/tests/js.rs` or
`swiftforge-webapi/tests/webapi.rs`. This is a tree-walking interpreter, not a
JIT. Gaps are documented, never faked.

## Language

| Feature | Status |
|---|---|
| Numbers, strings, booleans, null, undefined | ✅ |
| Arithmetic / comparison / logical operators | ✅ |
| `let` / `const` / `var` | ✅ |
| Functions, closures, recursion | ✅ |
| `if` / `else`, `while`, `for` | ✅ |
| `return`, `throw` | ✅ |
| Objects and arrays (literals, index, length) | ✅ |
| Member access `.` and `[]`, assignment | ✅ |
| `new` (user constructors) | ✅ |
| Ternary, `++`/`--`, compound assign | ✅ |
| `===` / `==` (common cases) | ✅ |
| Arrow functions | ✅ |
| Classes, `this` in methods (beyond `new`) | ⚠️ minimal |
| Template literals | ✅ | `${...}` substitutions |
| Promises (then/catch, resolve/reject) | ✅ | microtask queue |
| async/await | ⚠️ | async runs sync; await of fulfilled only |
| ES modules (import/export) | ⚠️ | default/named/namespace; absolute specifiers |
| Math / JSON.stringify / Object.keys | ✅ | subset |
| Modules, promises, async/await | ✅ (M4, subset) |
| Proxy, WeakMap, Symbol, typed arrays | ❌ (later) |
| GC | ❌ (arena/RC only; no tracing GC yet) |
| JIT / optimization tiers | ❌ (M9) |

## Host objects (Web API)

| API | Status |
|---|---|
| `document.getElementById` | ✅ |
| `document.createElement` / `createTextNode` | ✅ |
| `element.appendChild` | ✅ |
| `element.textContent` (get/set) | ✅ |
| `element.setAttribute` / `getAttribute` | ✅ |
| `element.classList.add/remove/contains` | ✅ |
| `element.addEventListener` + bubbling dispatch | ✅ |
| `console.log` | ✅ |
| `setTimeout` / `clearTimeout` / `setInterval` | ✅ (virtual clock) |
| `requestAnimationFrame` | ❌ |
| `fetch`, storage, `URL` | ❌ (M3+) |

## Execution model

- Single-threaded, tree-walking; call-depth guard (2000) prevents runaway
  recursion. Timers use a virtual clock and drain after the initial script.
- No site isolation; no GC pauses to measure yet.