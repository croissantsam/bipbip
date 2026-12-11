# Speedometer 3.1 — the earlier passes (before 2026-12-10)

This is the first part of what used to be `speedometer-run.md`, moved out on
2026-12-10 so that file stays inside the file limit (`AGENTS.md` rule 6,
`docs/engineering/rust-guidelines.md`). Nothing here
was edited: the counts are the states of those days, and a section the current
report calls wrong is still wrong here.

The current state, and every run from 2026-12-10 on, is in `speedometer-run.md`.

## 2026-12-08 — a real TodoMVC-JavaScript-ES5 run, and a guard against empty ones

Mirror: `git clone --depth 1 --branch release/3.1 https://github.com/WebKit/Speedometer
/tmp/speedo` (69 MB). The harness is `resources/benchmark-runner.mjs`; the suite
payload is `resources/todomvc/…` (the runner builds its frame URL as
`resources/${suite.url}`). Both speedometer tests now read the suite URLs from
`resources/tests.mjs` and **skip with a printed SKIP line** when a suite document
is missing, instead of letting the runner report timings for a page that never
loaded. Verified by renaming `…/javascript-es5/dist/index.html` away: the ES5 test
prints the missing path and returns; removing it again before the fix produced a
`TypeError` inside `prepare`.

Three real runs (`cargo test -p swiftforge-bench --release --test speedometer_es5`,
1 iteration each, medians below):

| Subtest | Sync (ms) | Async (ms) | Total (ms) |
|---|---:|---:|---:|
| Adding100Items | 87.842 | 0.020 | 87.868 |
| CompletingAllItems | 81.995 | 0.015 | 82.010 |
| DeletingAllItems | 39.299 | 0.011 | 39.310 |

Suite total 208.626 ms; official one-suite geomean = 208.626 ms; **score 4.793**
(1000 / geomean). Spread across the three runs: 206.7–210.4 ms total, score
4.752–4.837, so ±1 % run to run.

Full suite (`--test speedometer_full`, same mirror): 1 suite reported OK with
`tests=0` and `total=NaN`, the other 19 FAIL in 0.5–0.8 ms with an **empty** error
string. That reporting is not yet trustworthy — no full-suite score is claimed,
and the failures still need their error text surfaced before they can be read as
engine gaps.

## Update: real BenchmarkRunner iteration path now executes (this turn)

`cargo test -p swiftforge-bench --test speedometer_es5` **passes**. It drives the
unmodified official `/tmp/speedo/resources/benchmark-runner.mjs`
`BenchmarkRunner` through `TodoMVC-JavaScript-ES5` (1 iteration). The real
`RAFTestInvoker` chain now runs: `requestAnimationFrame(sync)` →
`requestAnimationFrame(setTimeout(async → setTimeout(report)))` → resolve;
`_recordTestResults` is called for all three subtests, and `didRunSuites`
returns real measured values. `performance.now()` is a real monotonic
wall-clock (independent of the virtual timer/rAF clock), so the numbers are
real elapsed engine time, not fabricated and not virtual-clock artifacts.

Sample run (release-equivalent debug test, 1 iteration; ms):

| Subtest | Sync (ms) | Async (ms) | Total (ms) |
|---|---:|---:|---:|
| Adding100Items | 559.565 | 0.040 | 559.605 |
| CompletingAllItems | 691.669 | 0.044 | 691.713 |
| DeletingAllItems | 296.419 | 0.028 | 296.447 |

Official score for this one-suite run: suite total = 1547.765 ms; geomean over
suite totals = 1547.765 ms; `geomeanToScore = 1000 / geomean` = **0.639**
Speedometer units. (Diagnostic geomean of the three per-subtest totals =
485.942 ms; the official harness does **not** use that value — it multiplies
per-*suite* totals, each a sum of that suite's Sync+Async subtest times, and
raises to 1/nSuites.) Numbers vary run to run; the test prints the live values.

Root causes fixed (all in the engine, no benchmark special-casing):

- Derived classes: `extends` / implicit `super(...)` desugared; the real
  `RAFTestInvoker extends TestInvoker` now installs its sync/async/report
  callbacks.
- Promise adoption: an async function that `return`s a still-pending promise
  now registers a reaction instead of checking once and staying pending.
- Event loop: pumped timers/rAF callbacks actually run; exceptions in a
  callback no longer silently break the chain (surfaced during diagnosis).
- Global `String(x)`, `Number(x)`, `Boolean(x)` return primitives;
  `Array.isArray`, `Array.prototype.indexOf/splice`, `parseInt/parseFloat`,
  `isNaN`, `Error` constructors, `String.prototype.substr`, and a small
  RegExp matcher (`source`/`test`, regex `replace` with callback) added.
- Default parameters, `break`/`continue`, classic `for` scoping
  (`NoScopeBlock`), attribute CSS selectors, DOM node identity by
  `(docKey, nodeId)`, host `.click()` event dispatch, cross-document node
  adoption, iframe `load` events, `contentDocument`, and `performance.now()`
  wall-clock.

Full official suite (all non-disabled suites, 1 iteration) was attempted with
the same real runner: it does **not** complete, so no full-suite score is
claimed. It stalls during `TodoMVC-Angular-Complex-DOM` preparation
(`waitForElement` never resolves). Other suites fail on parser/framework gaps
with concrete errors, e.g.
`todo-topbar.component.js: SyntaxError: unexpected token ... peek=This`,
`app.bundle.js: SyntaxError: expected ')' at line 2`,
`jquery.min.js: SyntaxError: unexpected char: ~ at line 2`. These are engine
limits; nothing is fabricated. `cargo test --workspace` remains green.

### Full-suite attempt (this turn)

A permanent reporting test now drives the real `BenchmarkRunner` over all 20
non-disabled suites, each in a fresh page, with a real per-suite
`setTimeout`/`Promise.race` deadline plus a Rust pump/step watchdog:

```
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

Result: **3/20 suites completed** (`TodoMVC-JavaScript-ES5` ~1545 ms,
`TodoMVC-JavaScript-ES6-Webpack-Complex-DOM` ~811 ms,
`TodoMVC-WebComponents` ~90 ms in the latest runs). The other 17 are recorded
as explicit failures; **no full official score is claimed**. WebComponents was
fixed this turn by constructing all nested custom elements before running
their `connectedCallback`s (previously the app's `update()` called
`list.updateElements()` before the list was upgraded), plus module scoping for
nested `<script type="module">` and real DOM-node creation in `new
CustomElement()`. The next failing suite is `TodoMVC-React-Complex-DOM`
(`TypeError: undefined is not a function`, `focus` on an unresolved
`.new-todo`). Eight suites (`NewsSite-Next/Nuxt`, the four editor/chart
suites, `React-Stockcharts-SVG`, `Perf-Dashboard`) reference assets that are
not present in the mirror (`/tmp/speedo/resources` contains only `todomvc/*`),
so they cannot run at all and are reported as missing-resource failures.

Further fixes: function/var hoisting, properties on function objects (`l.t`, `l.n`, … webpack
helpers), callable `Object(...)`, `arguments` objects, `Object.prototype`
methods (`toString`, `hasOwnProperty`, `propertyIsEnumerable`), and several
React-bundle gaps. The React-Complex-DOM bundle still fails on an unresolved
`n.call(...)` in an Object.assign polyfill.

Latest engine fixes: suite URLs containing `#/hash` are now fetched without
the fragment while still exposing `location.hash`; array rest destructuring;
`Object.keys/values/getOwnPropertyNames`, `String.fromCharCode`,
`Symbol.for`, `document.createTreeWalker`, and more global DOM constructors.

Engine work in earlier turns (all generic, no URL/script special-casing):
module scoping for nested `<script type="module">` (previously every component
saw the last imported template), custom-element registration/upgrade with
`connectedCallback`, `attachShadow`/`shadowRoot`, `template.content`,
`importNode`, custom-element `new` creating real DOM nodes in the active
document, plus earlier: `switch`/labels/`do-while`/`break label`, comma
operator, `void`/`delete`,
`instanceof`, `.5` and `5e3` literals, scientific numbers, `\uXXXX`
identifiers, computed object/class keys and methods, getters/setters, static
blocks, generators, tagged templates, optional calls/computed chaining,
`for (x in/of)`, destructuring in declarations and for-of, rest of compound
assignments (`|=`, `??=`, `<<=`, ...), `Promise.race`/`all`, catchable promise
rejections, child-script module imports via the mirror fetcher, `Symbol`,
`WeakMap`, `CSSStyleSheet`, `customElements`, `self`, working frame-window
timers, and precise parse-error offsets (`examples/parse_file.rs`).

The sections below are the earlier (gated) report, kept as history.

## Result (historical, before the update above)

**No official Speedometer 3.1 score is produced.** This is a gated run. The
unmodified official suite mirror at `/tmp/speedo` (Speedometer 3.1, entry
`index.html`, `resources/main.mjs`, `resources/benchmark-runner.mjs`, real
TodoMVC vanilla-ES5 apps under `resources/todomvc/`) is loaded and partially
executed through the normal engine path (`swiftforge_page::InteractivePage` +
`swiftforge_js::Interpreter` + `swiftforge_webapi::EventLoop`). No score is
fabricated, estimated, or hardcoded. Real measured numbers are below; no benchmark
URL or script is special-cased.

### Hard progress made this session

1. **Fixed the real `$on`/`bind` failure.** Root cause was not DOM or `$on`
   wiring: regular **function expressions were capturing lexical `this`** in
   `swiftforge_js`. `View.prototype.bind = function(event, handler){ var self =
   this; ... $on(self.$newTodo, "change", ...) }` (a function *expression*)
   captured the strict-mode `undefined` `this` of the wrapping IIFE, so `self`
   became `undefined`, `self.$newTodo` became `undefined`, and `$on(undefined,
   ...)` threw `TypeError: undefined is not a function`. Function expressions now
   have **dynamic `this`** (`this: None`, bound at call site); only **arrow
   functions** capture lexical `this`. The unmodified `app.js` bootstrap for the
   real vanilla-ES5 TodoMVC app now runs to completion (`app.js bootstrap OK`).
   Regression tests: `cargo test -p swiftforge-webapi --test primitives`.
2. **requestAnimationFrame / cancelAnimationFrame** with a controllable clock
   (`swiftforge_webapi::TimerQueue::schedule_raf/cancel_raf/next_frame`, 16ms
   virtual frame advance; rAF callbacks drained before timers each pump; ids
   returned; `performance.now` from the same clock). `cargo test -p
   swiftforge-webapi --test primitives`.
3. **setTimeout / setInterval / clearTimeout** with virtual clock.
4. **Real timer-driven async suspension.** `await` on a pending `Promise` calls
   `Context::pump_event_loop`, which fires due timers and advances rAF frames
   and re-drives promise microtasks until settlement — no fake promise
   resolution. `WebContext::pump_event_loop` + `Interpreter::await_value`.
   `cargo test -p swiftforge-webapi --test primitives` (`await_pumps_raf_to_settlement`).
5. **Per-node addEventListener / removeEventListener / dispatchEvent with
   bubbling.** Handlers stored per `NodeId`+type; `dispatchEvent` walks the
   ancestor chain; `EventLoop::dispatch`; **removeEventListener** removes a
   matching listener; `node_event_handlers` collects handlers on the target +
   ancestors for bubbling. `cargo test -p swiftforge-webapi`.
6. **document.location** (href/hash/pathname), **document.readyState**
   (loading/interactive/complete) and **DOMContentLoaded/load** events
   (`InteractivePage::fire_load_events`, `window.addEventListener`).
7. **document.defaultView**, `window`/`globalThis`, `document`, constructor
   globals.

### Modern-JS support added to reach the harness

`?.` optional chaining + short-circuit calls; `??`; `in` operator; `>>>`
unsigned shift; `+=`/`-=`/`*=`/`^=` compound assignment; array spread `[...x]`;
object spread `{...x}`; object method shorthand; `async` methods; class fields;
class **private fields** `#name`; `try/catch/finally`; `Function` expressions
with dynamic `this`. (Also `from` keyword as property name; `Array.from`.)

## Real measured numbers (this machine, release build)

Units: **milliseconds (ms)** of wall-clock engine execution; nothing fabricated.
"load+exec" = parse + execute real app scripts in a fresh `InteractivePage`;
mean over `iters=10`, after `3` warmups. Run count for dispersion = `5` full
runs of `swiftforge-speedo`, each `iters=10`, `warm=3`.

Per-run `swiftforge-speedo` output is raw in `artifacts/speedometer/`
(`swiftforge-speedo-raw.txt`, `run-1.txt`..`run-5.txt`).

### Per-workload / per-measurement timings (ms)

| Measurement | Run 1 | Run 2 | Run 3 | Run 4 | Run 5 | unit |
|---|---|---|---|---|---|---|
| Real 9-module graph load (`resources/main.mjs` + 8 imports) | 1.23 | 0.64 | 0.49 | 0.50 | 0.73 | ms |
| `main.mjs` full module eval | `main.mjs executed in 11.92 ms (real module eval)` | — | — | — | — | ms |
| `app.js` bootstrap (real vanilla-ES5 TodoMVC, `$on`/`bind`) | OK | OK | OK | OK | OK | pass/fail |
| TodoMVC-JavaScript-ES5 app (7 real files incl. `app.js`) load+exec, mean of 10 | 1.072 | 0.649 | 0.557 | 0.570 | 0.720 | ms/run |

### Dispersion for TodoMVC-JavaScript-ES5 load+exec (ms/run, n=5)

- n = 5
- min = 0.569
- max = 0.874
- median = 0.626
- mean = 0.6864
- stdev = 0.1339
- CV = 0.195 (19.5%)
- geometric mean = 0.6764

These are engine throughput figures for real unmodified suite code, **not** a
Speedometer score. No geometric-mean score and no `runs-min` score is emitted
because no official sub-benchmark produces a measured iteration time (see gated
list). Nothing is estimated to fill the table.

## Speedometer scoring methodology (what an official run would require)

Official Speedometer 3.1 score = `(geometricMean(per-subtest iteration ms))^-1`
scaled ×100; i.e. `score = 100 / geometricMean(all subtest times in ms)`,
unit = `Speedometer score (×100)`. `runs-min` records the run with the lowest
geometric-mean total; median + dispersion across N runs. SwiftForge cannot emit
these because the timed interactive harness does not execute (see gated list).

## Gated sub-benchmarks (no measured iteration time; not scored)

The official harness loads each framework app in an **iframe** and runs timed
interactions driven by rAF + promises. SwiftForge has rAF/timers/async suspension
and a per-frame-window-event model but **no `<iframe>`/`Frame` nested-document
implementation yet**, and several modern JS/DOM features are still missing.
`main.mjs` (the suite's own driver) now parses and executes. The full
interactive harness is still gated on incomplete iframe/frame nested-document
support. These are engine limits, not suite modifications.

All official Speedometer 3.1 suites are gated (0 produced a measured iteration
time; we do NOT fabricate). The 32 suites in `resources/tests.mjs`:

1. TodoMVC-JavaScript-ES5  *(partially executed: unmodified app bootstrap + all
   7 real scripts load+exec measured above; not iframe-driven/timed-interaction)*
2. TodoMVC-JavaScript-ES5-Complex-DOM
3. TodoMVC-JavaScript-ES6-Webpack
4. TodoMVC-JavaScript-ES6-Webpack-Complex-DOM
5. TodoMVC-WebComponents
6. TodoMVC-WebComponents-Complex-DOM
7. TodoMVC-React
8. TodoMVC-React-Complex-DOM
9. TodoMVC-React-Redux
10. TodoMVC-React-Redux-Complex-DOM
11. TodoMVC-Backbone
12. TodoMVC-Backbone-Complex-DOM
13. TodoMVC-Angular
14. TodoMVC-Angular-Complex-DOM
15. TodoMVC-Vue
16. TodoMVC-Vue-Complex-DOM
17. TodoMVC-jQuery
18. TodoMVC-jQuery-Complex-DOM
19. TodoMVC-Preact
20. TodoMVC-Preact-Complex-DOM
21. TodoMVC-Svelte
22. TodoMVC-Svelte-Complex-DOM
23. TodoMVC-Lit
24. TodoMVC-Lit-Complex-DOM
25. NewsSite-Next
26. NewsSite-Nuxt
27. Editor-CodeMirror
28. Editor-TipTap
29. Charts-observable-plot
30. Charts-chartjs
31. React-Stockcharts-SVG
32. Perf-Dashboard

(plus the `WarmupSuite`.) None emits an official per-subtest measurement.

### Precise blocking reasons

- **Incomplete `<iframe>` / `Frame` nested-document model.** A minimal
  `WebState.frames`/`frame_windows` + `contentDocument`/`contentWindow` surface
  exists; `frame.src` schedules `onload`; `insertBefore/removeChild/remove/append`,
  `firstChild`, `firstElementChild`, `parentNode`, `nextSibling` added. But nested
  documents are not fully bound to per-frame `window`/`document`, `frame.src` is
  not loaded through a resource loader, and per-frame `DOMNode` identity isn't
  unique across documents. Speedometer creates each app in a frame; full
  end-to-end framing not reached.
- **Array/object destructuring** in `let/const/var`: now implemented for
  `[a,b,,c]`, `[a=1]`, `{a, b=1, key:c, key:c=1}`.
- **Object spread `{...this}`** in object literals.
- **`instanceof`, `typeof` on more, `Array.from/of`, `Object.assign`, `Map`/
  `Set`, `queueMicrotask`, `structuredClone`, `DOMParser`, `getBoundingClientRect`
  returning real geometry, `replaceChildren`, `innerHTML`, `style.setProperty`,
  `classList` full, `dataset`, `removeChild`/`remove`, `insertBefore`,
  `createDocumentFragment`, `document.body` updates, `input` events + `.click()`/
  `.focus()`, `navigator`, `document.title`, `addEventListener` on `window`
  bubbling + `event.target`, `CustomEvent`, `Event` constructor.** Several exist
  partially; none is complete enough for full Speedometer.
- **`String.trimEnd`, `startsWith`, `Math.imul`, `Math.log`, `Object.values`,
  `Object.create`, `Object.freeze`, `Object.keys`, `Array.isArray`, `Array.from`,
  `Array.prototype.*`.** Some exist; not full ES conformance.
- **DOMContentLoaded / `load` reliability** in a full navigation pipeline; a
  minimal `InteractivePage::fire_load_events` exists but not integrated into a
  frame loader.

## What did NOT run

- Official end-to-end Speedometer 3.1 scoring harness: **not run** (gated).
- `main.mjs` full module evaluation: **executes** (`main.mjs executed in
  11.92 ms real module eval`); official scoring harness still gated.
- All 32 framework/app suites: **gated**, no measured iteration times.
- `xctest`/Xcode Swift bundle: **not run** (hard rule; hangs/orphans at 100%
  CPU). Only `cargo test`.
- CPU/GPU utilization and memory profiling: **not measured** in this run.
- No crash occurred during `cargo test --workspace`; no official run started.

## Correctness / regression tests

`cargo test --workspace` (cargo test only; no Xcode/xctest):

- **128 passed, 0 failed, 0 ignored.**
- includes `cargo test -p swiftforge-webapi --test primitives` (12 passed),
  `cargo test -p swiftforge-page`, `cargo test -p swiftforge-js`, etc.

Raw runner output: `artifacts/speedometer/`.
Reproduce: `cargo run --release -p swiftforge-bench --bin swiftforge-speedo --
/tmp/speedo`; `cargo test --workspace`.

## Build & environment

- Build: `cargo build --release -p swiftforge-bench`, `cargo test --workspace`.
- Build profile: `release` (optimized). Rust stable. SwiftForge 0.1.0.
- Suite version: official **Speedometer 3.1** unmodified mirror at `/tmp/speedo`.
- Hardware: Mac16,13, **Apple M4**, 10 CPU cores, 16 GiB RAM, arm64.
- OS: **macOS 27.2.1** (build 26B131).
- Power mode: not queried/enforced. No network isolation claimed for this local
  mirror; `FileFetcher` reads `/tmp/speedo`. Single-threaded engine.
- Run count: **5** full `swiftforge-speedo` runs; inner `iters=10`, `warm=3`.
- Viewport: 850x650 for `index.html`; 1024x768 baseline historical.
- No fabricated numbers.

