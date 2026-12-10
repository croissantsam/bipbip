# Speedometer 3.1 run report — SwiftForge

## Current state (2026-12-10, third run): 14 of 20 answer OK, 6 fail on their own errors

`cargo test -p swiftforge-bench --test speedometer_full -- --nocapture` on the
`release/3.1` mirror: **14 of the 20 non-disabled suites answer OK and 6 fail**,
and every line prints `tests=N/expected`, so no suite hides a short or empty
step list. A page error now fails a suite, which is why the two editor suites
and three suites the older sections counted as OK are red. **No full score is
claimed**: the official score needs 20 of 20. Evidence is the 2026-12-10 (third
run) section at the end of this log; that is the run to compare against.

The sections below are earlier passes, kept as history. Two of them are known
wrong now: the 2026-12-10 first section counts 17 suites as doing real work
while two of them threw on every click, and the second run's timings were taken
on a busy machine. Their lower counts (3, 4, 5 and 6 of 20) are old states too.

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

## 2026-12-08 — the full harness now measures, and four suites complete

The full-suite test used to report `OK ... tests=0 total=NaN` for any suite
whose run never recorded a test: `BenchmarkRunner._finishRunAllSuites` calls
`didRunSuites` from its `finally`, so a suite that failed during `prepare` still
delivered empty measurements, and `_finalize` then printed `geomean=1`,
`score=1000` — a result-shaped value for a suite that never ran a test.
`tests/speedometer_full.rs` now fails a suite that recorded no test, prints the
20 last console lines and the runner phase it reached, and keeps the
`SKIP`-when-the-mirror-is-missing guard.

**Why every suite measured nothing in the full run** (while the dedicated
`speedometer_es5` test measured fine): `swiftforge-js` kept its ES-module cache
(`MODULE_CACHE`) in a thread-local, so the throwaway page that discovers the
suite list evaluated `benchmark-runner.mjs`/`tests.mjs` once and the page under
test got those module instances back — with the *first* page's `global`
environment, and therefore its `document` and its timers. The awaited promise of
`RAFTestInvoker.start()` could never settle there (`pump_event_loop` found no
rAF), `await` gave up ("no events"), and the suite completed with zero tests.
The cache is now a field of `Interpreter` (`tests/module_cache.rs`), so a second
document on the same thread evaluates its own modules.

Other engine fixes this run needed, all general (no benchmark special-casing):

- **Named function expressions** bind their own name (`runtime/eval.rs`);
  without it `rgb$1.gamma = rgbGamma` inside `function rgbGamma` threw a
  `ReferenceError` and observable-plot never loaded.
- **`F.prototype = obj`** writes the constructor's prototype slot, not a static
  property (`runtime/member/set.rs`), so ES5-style inheritance works and
  `instanceof` walks the assigned object (`tests/prototype.rs`). d3-color's
  `Rgb.prototype = new Color` was the concrete blocker.
- **`document.implementation.createHTMLDocument(title)`** is a real inert
  document in the registry (`dom/handle.rs`); jQuery builds its HTML parser on
  it.
- **`history` is a global binding**, not only a `window` property
  (`context/install.rs`); Vue's bundle starts with `history.replaceState = …`.
- **A classic `<script src>` is not a module** (`context/frames.rs`): its top
  level runs with `this === window` and its `var`s are globals, which is how UMD
  bundles publish themselves; only `type="module"` gets module semantics.
- **Bare identifiers fall back to the global object** (`get_global`), so
  `window.X = …` is readable as `X`, as in a browser.
- Top-level `this` for classic scripts is `window` (`Interpreter::run_with_this`,
  `EventLoop::run`).
- `content_document` computed a frame URL inside the `insert` statement that
  already borrowed the frame map mutably; the borrow is now released first (this
  panicked the whole run at suite 6).

Result of `cargo test -p swiftforge-bench --release --test speedometer_full --
--nocapture`, one iteration, mirror `/tmp/speedo` at Release/3.1 (`1386415`):

| Suite | Total (ms) | Tests | Status |
|---|---:|---:|---|
| TodoMVC-JavaScript-ES5 | 217.869 | 3 | OK |
| TodoMVC-JavaScript-ES6-Webpack-Complex-DOM | 278.282 | 3 | OK |
| Editor-TipTap | 3.987 | 2 | OK |
| Charts-observable-plot | 3.744 | 3 | OK |
| TodoMVC-WebComponents, TodoMVC-jQuery, TodoMVC-Backbone, TodoMVC-Svelte-Complex-DOM | — | 1 each | fail in the second test step |
| Editor-CodeMirror, Charts-chartjs | — | 2 / 3 | fail on a bundle error at load |
| React-Complex, React-Redux, Angular-Complex, Vue, Preact-Complex, Lit-Complex, Perf-Dashboard | — | 0 | fail in `prepare` |
| NewsSite-Next, NewsSite-Nuxt, React-Stockcharts-SVG | — | 0 | event-loop budget exhausted (20 000 pumps) |

**4 of 20 suites complete; NO FULL OFFICIAL SCORE is claimed.** The remaining
failures are app-level (framework event/DOM behaviour), not measurement gaps:
the ones with one test recorded throw inside the second test's DOM work, and the
`prepare` failures come from the bundles' own `TypeError`s during initialisation
(each is listed with its module, line and offset in the run output).

## 2026-12-08 (second pass) — frames get a real document lifecycle, and the 16 stay open

Trying to get the other suites through turned up four engine gaps that a
browser provides and this engine did not. Each is general (nothing about the
benchmark is special-cased), and each is now implemented:

- **A frame is a document with a lifecycle.** `DOMContentLoaded` was only ever
  faked for `window` listeners on the top document: nothing dispatched it at
  `document`, and a frame never got `DOMContentLoaded` or `load` at all. Pages
  bootstrap from those (`document.addEventListener("DOMContentLoaded")` —
  jQuery's ready, Angular's bootstrap, Vue's mount, Lit, Svelte, custom
  elements), so a framework app inside the suite's `<iframe>` never started.
  `swiftforge_webapi::fire_document_ready` now dispatches `DOMContentLoaded` at
  the document (bubbling, `readyState` `loading → interactive → complete`), then
  the window's `load`, and both the webapi frame loader and
  `InteractivePage::run_frame_scripts` call it. Handler exceptions are recorded
  instead of dropped.
- **Frames share their embedder's pump.** A frame page has its own
  `WebState`, so its timers and `requestAnimationFrame` never fired while the
  parent awaited: `await` pumped the parent's queue only. `WebState.child_loops`
  lists the frames an embedder drives and `pump_event_loop` walks them depth
  first.
- **Uncaught microtask errors are reported.** `drain_microtasks` used to return
  the first error to a caller that usually discarded it (`let _ =`), so an app
  that failed inside a promise reaction failed invisibly. The engine now tells
  the host (`Context::report_error`) and keeps draining; `WebContext` pushes
  `[uncaught] …` into the captured console, which the harness prints on failure.
- **`location` is a URL record, not just a path.** `protocol`, `host`,
  `hostname`, `port` and `origin` were missing, so React Router's own
  `createURL` threw `No window.location.(origin|href) available …` before the
  app mounted. They are now filled from the document URL in the top document and
  in frames.
- Frame scripts get the page's step budget (`set_step_budget` now also sets
  `child_step_budget`); the 2 M engine default is spent by a framework bundle.

The harness also records, per failing suite, the last 40 DOM calls the test made
and the frame's node count/HTML after each step, which is what showed that the
jQuery suite's document still has 31 nodes (the app shell, no list) after
`Adding100Items`.

**Result: still 4 of 20 suites complete** (ES5 225 ms, ES6-Webpack 299 ms,
Editor-TipTap 3.8 ms, Charts-observable-plot 4.3 ms); **no full score is
claimed.** What is now known about each remaining blocker:

| Suite(s) | Where it stops now |
|---|---|
| TodoMVC-jQuery | app's `Handlebars.compile` of the list template fails inside the suite frame (`Parse error … Expecting , got 'OPEN_BLOCK'`) although the same bundle and template compile in a bare interpreter, in a page and in a frame in isolation; `App.init` aborts before `bindEvents`, so the list never fills |
| TodoMVC-Backbone, -Svelte, -WebComponents | one test recorded, then the second test's `querySelector("… .toggle")` returns null (`TypeError`): same empty-list shape |
| TodoMVC-React-Complex, -React-Redux, -Preact, -Angular, -Vue, -Lit, Perf-Dashboard | `prepare()`'s `waitForElement` gives up (its `await` has nothing left to pump) and the following `.focus()` throws; React-Complex now gets past its router and fails deeper in `app.bundle` (line 2, offset 140515) |
| Editor-CodeMirror, Charts-chartjs | child script error while the bundle loads (CodeMirror: `theme`; chartjs: `RangeError: call stack exceeded`) |
| NewsSite-Next, -Nuxt, React-Stockcharts-SVG | event-loop budget exhausted (20 000 pumps; Nuxt reports its own `[nuxt] error caught during app initialization` at `entry.30f4d108.js` line 1 offset 6620) |

## 2026-12-08 (third pass) — the Handlebars/jison failure in the suite's real frame, fixed: 5 of 20

The jQuery suite was first *reproduced*, not guessed at: a scratch harness loaded
the suite's `resources/todomvc/architecture-examples/jquery/dist/index.html`
through `iframe.src` exactly as the runner does, pumped the frame, and probed
`Handlebars` inside it. The important finding: `Handlebars.compile` is **lazy** —
it only parses at the first call — so every "compile works" probe taken earlier
had proved nothing. Parsing runs jison, and jison is where the engine was wrong.

Each cause below is a general engine defect, fixed in the engine (no
Speedometer-specific code, no patched `handlebars.min.js`):

- **`window` event-handler attributes and `hashchange`.** `"onhashchange" in
  window` was false, so `director.min.js` (jQuery TodoMVC's router) took its
  legacy branch and called `document.open()`. `WINDOW_EVENT_HANDLER_ATTRS` +
  `install_window_event_handlers()` + `mark_location()` now provide the handler
  attributes; `location.href`/`location.hash` assignment updates the URL and
  queues an asynchronous `hashchange` with `oldURL`/`newURL` to listeners and
  `window.onhashchange`.
- **Regex escapes and lazy quantifiers.** `\xHH`, `\uHHHH`, `\u{…}`, `\0`,
  `\f`, `\v` and `\b` inside a class were left undecoded (`[^\x00]` became
  `[^x0]`, a character class that matches almost everything), and `*?`/`+?`
  quantifiers were parsed as greedy. `regex.rs` now decodes both in and outside
  classes, allows an escaped range endpoint, and tries a lazy quantifier from
  its minimum upwards.
- **`Array.prototype.slice` with negative indices.** jison pops its parse stack
  with `stack.slice(0, -n * 2)`; the engine ignored the negative bound.
- **Builtin methods ignored their call-time receiver.** `[].slice.call(arguments, 1)`,
  `Array.prototype.push.apply(a, xs)` and `'  x  '.trim.call(s)` all ran on the
  receiver they were *read* from. `get_member` now returns a re-dispatch
  trampoline for array/string builtins, `Array.prototype` exposes the same
  implementations generically, and a bounded depth guard turns a pathological
  re-dispatch into a `RangeError` instead of a stack overflow.
- **`Function(...)` stringified its arguments with `ToString`** (so jison's
  compiled parser body became `[object Object]`): each argument now goes through
  `ToPrimitive(string)` first, as the spec says.
- **String and template literal escapes** only decoded `\n`, `\t`, `\r`; `\xHH`,
  `\uHHHH`, `\u{…}`, `\b`, `\f`, `\v`, `\0` and line continuations now work,
  which is what jison builds its action code and patterns from.
- **`document.createEvent(type)`** ignored the interface name, so
  `createEvent("CustomEvent").initCustomEvent(…)` (Svelte's event helpers,
  `_dispatchSubmitEvent`) was missing; the object now carries the matching legacy
  initialiser (`initEvent`, `initCustomEvent`, `initKeyboardEvent`,
  `initMouseEvent`).

**Result: 5 of 20 suites complete** — TodoMVC-JavaScript-ES5 219 ms,
TodoMVC-JavaScript-ES6-Webpack-Complex-DOM 304 ms, **TodoMVC-jQuery 883 ms**
(3 tests; was blocked on Handlebars), Editor-TipTap 3.8 ms,
Charts-observable-plot 4.4 ms. No full score is claimed: a score needs all 20.

### Remaining blockers, measured after these fixes

| Suite | Where it stops now |
|---|---|
| TodoMVC-WebComponents | test 1 passes, the frame holds 6 627 nodes, but `page.querySelectorAll("todo-item", …)` answers an empty list: the items live in shadow roots and `shadowRoot` is not implemented |
| TodoMVC-React-Complex | boots further than before and aborts in React itself: minified error #152, "Nothing was returned from render" (component `Component`) |
| TodoMVC-React-Redux, -Vue | `prepare()`'s `waitForElement` never sees the element, then `.focus()` throws |
| TodoMVC-Angular-Complex-DOM, -Preact-Complex-DOM | same `waitForElement` timeout (≈2.9 s) |
| TodoMVC-Backbone, -Svelte-Complex-DOM | test 1 passes but the list is empty, so `checkboxes[i].click` is `undefined` — the Enter key never adds a todo in these apps |
| TodoMVC-Lit-Complex-DOM | bundle load: `e.constructor.createProperty` is `undefined` (Lit needs static inheritance on the class) |
| NewsSite-Next, NewsSite-Nuxt, React-Stockcharts-SVG | `event-loop budget exhausted (20000 pumps)`: the app never settles |
| Editor-CodeMirror | child bundle error at load inside `theme` (CodeMirror's own function) |
| Charts-chartjs | child bundle `RangeError: call stack exceeded` |
| Perf-Dashboard | `page._frame.contentWindow[functionName]` is `undefined` in `prepare()` |

The harness gained two diagnostics while chasing these: `SF_DUMP_DRIVER=1`
writes the generated driver module to `/tmp/driver_<suite>.mjs` (so an error's
line:offset can be read back), and `SF_DEBUG_SCRIPTS=1` prints each frame script
before it runs. `SF_DEBUG_CALL=1` still prints the callee expression of a
not-a-function call, which is how the shadow-DOM and checkbox failures above
were named.

## 2026-12-08 — Array identity, `Function.length`, `new Function`, `with`: Backbone is green

Same mirror and 1 iteration. This pass did **not** obtain a valid 20/20 run:
`TodoMVC-Vue` never finishes (still running after 120 s; killed with SIGKILL), so
the full-suite test cannot reach its scoring code. The numbers below are
per-suite runs (`SF_SPEEDO_ONLY=<name>`), in that order, so a hang in one suite
no longer hides the others.

Engine fixes (all in the engine; no benchmark special-casing):

- **`Array.prototype` methods are generic again, but as one function per name.**
  `[].push === Array.prototype.push`, `a.push === a.push`, and an extracted
  method (`var push = arr.push`, which jQuery installs on `jQuery.fn`) applies to
  whatever `this` it is called with. Array-like receivers are materialised and
  the mutators are written back; a string receiver is re-dispatched on its
  content. This is what ended the `RangeError: receiver re-dispatch recursion
  (push)` loop that kept Backbone's collection empty. Typed arrays carry the
  read-only subset (`slice`, `join`, `map`, …) on their own prototypes.
- **`Function.prototype.length` / `name`** were missing. Underscore's
  `restArguments` reads `func.length` to place its rest array, so every
  `_.pick(options, viewOptions)` answered `{}` and `Backbone.View` lost
  `this.model` (`this.model.toJSON()` was the first crash).
- **`new Function(body)` returned an object, not a function**: the `[[Construct]]`
  path only accepted a returned `Object`/`Promise`. A returned `Function` now
  wins, as the spec says. Underscore compiles every template through it.
- **`with (object) stmt`** is now parsed and executed (names the object has
  resolve to its properties, other names resolve outward). Underscore's template
  body is a `with` block, so `_.template` used to fail with `with is not
  defined`.
- **`element.click()`** is a real method now (it dispatches a trusted,
  bubbling, cancelable `MouseEvent` at the node); before, only the host could
  raise a click.
- **`sort` was O(n²)** — a selection sort with one JS comparator call per
  comparison. It now uses a native stable sort, keyed for the default
  comparator and with the comparator's error recorded then rethrown.
- `Set.prototype.clear` / `Map.prototype.clear` (the Svelte scheduler calls
  them), microtasks are drained after an event dispatch, and a listener that
  throws is reported instead of swallowed.

Per-suite results (release, 1 iteration):

| Suite | Result | Total |
|---|---|---:|
| TodoMVC-JavaScript-ES5 | OK | 270.268 ms |
| TodoMVC-JavaScript-ES6-Webpack-Complex-DOM | OK | 332.201 ms |
| TodoMVC-Backbone | OK | 381.744 ms |
| TodoMVC-jQuery | OK | 807.417 ms |
| Editor-TipTap | OK | 4.381 ms |
| Charts-observable-plot | OK | see note below |
| TodoMVC-Vue | hang | killed after 120 s |
| TodoMVC-WebComponents, -Svelte-Complex-DOM | FAIL | list never fills (test then calls a method on `undefined`) |
| TodoMVC-React-Complex-DOM | FAIL | `Method 'hasOwnProperty' not implemented` on a host object |
| TodoMVC-React-Redux, -Angular-Complex-DOM, -Preact-Complex-DOM, -Lit-Complex-DOM | FAIL | `undefined is not a function` inside the framework bundle |
| NewsSite-Next, NewsSite-Nuxt, Editor-CodeMirror, Charts-chartjs, React-Stockcharts-SVG, Perf-Dashboard | FAIL | `tests=0` (prepare) or partial |

`Charts-observable-plot` is the one hard regression of this pass: 4.4 ms before
it, 98.7 s, 116.2 s, and 100.4 s after (three runs; the last one with the native
sort). Fixing the O(n²) sort did **not** move the total, so the remaining cost is
elsewhere in the array/`member` path or in per-mutation layout; it needs its own
profile before it can be called understood. The suite still passes (`tests=3`),
it is just ~22 000× slower than the figure recorded earlier today.

**No score is claimed**: 6 of 20 suites pass, Vue does not terminate, and the
official geomean needs all 20.

## 2026-12-10 — 19 of 20 answer OK, two of those are false passes, one bundle fails

Mirror `/tmp/speedo` (Speedometer 3.1, branch `release/3.1`), unmodified
`benchmark-runner.mjs`. Command:

```
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

Debug `cargo test` profile, macOS, 10 CPUs, 1 iteration, whole run 203.9 s. The
harness is the official one; no suite or URL is special-cased.

| # | Suite | Result | Total (ms) | Subtests |
|---:|---|---|---:|---:|
| 1 | TodoMVC-JavaScript-ES5 | OK | 2346.477 | 3 |
| 2 | TodoMVC-JavaScript-ES6-Webpack-Complex-DOM | OK | 3076.946 | 3 |
| 3 | TodoMVC-WebComponents | OK | 7186.930 | 3 |
| 4 | TodoMVC-React-Complex-DOM | OK | 12919.795 | 3 |
| 5 | TodoMVC-React-Redux | OK | 16239.393 | 3 |
| 6 | TodoMVC-Backbone | OK | 1892.222 | 3 |
| 7 | TodoMVC-Angular-Complex-DOM | OK | 3369.963 | 3 |
| 8 | TodoMVC-Vue | OK | 1868.257 | 3 |
| 9 | TodoMVC-jQuery | OK | 7604.103 | 3 |
| 10 | TodoMVC-Preact-Complex-DOM | OK | 327.696 | 3 |
| 11 | TodoMVC-Svelte-Complex-DOM | OK | 259.954 | 3 |
| 12 | TodoMVC-Lit-Complex-DOM | OK | 64878.039 | 3 |
| 13 | NewsSite-Next | OK | 5302.857 | 3 |
| 14 | NewsSite-Nuxt | OK | 894.048 | 3 |
| 15 | Editor-CodeMirror | OK | 24.192 | 2 |
| 16 | Editor-TipTap | OK | 35.015 | 2 |
| 17 | Charts-observable-plot | OK | 6815.809 | 3 |
| 18 | Charts-chartjs | OK | 3721.357 | 3 |
| 19 | React-Stockcharts-SVG | FAIL | — | 1 |
| 20 | Perf-Dashboard | OK | 40108.879 | 3 |

`React-Stockcharts-SVG` is the only failure: its bundle throws `TypeError:
undefined is not a function` at module line 975 (and the same error from its own
click listener), so it reports 1 of 3 subtests.

**No full score is claimed.** The official score multiplies all 20 suite totals,
so one failing suite removes it.

**Two of the 19 OK lines are false passes.** `Editor-CodeMirror` and
`Editor-TipTap` each define exactly **two** subtests (`Long`, `Highlight`, in
`resources/tests.mjs`); an earlier note in this log said they reported 2 of 3.
That was wrong — nothing is missing, the suites have two. The real defect is
that neither suite does any work:

| Suite | Long | Highlight | Frame DOM at both steps |
|---|---:|---:|---|
| Editor-CodeMirror | 0.48 ms | 0.23 ms | 63 nodes, 0 `cm-` elements, 2015 chars of page text |
| Editor-TipTap | 39.79 ms | 0.34 ms | 61 nodes, 0 editor nodes, 1709 chars |

The frame is identical before and after both steps: no editor is ever created.
The page's own click listeners do nothing. For TipTap they throw, and the
engine reports three listener errors: `Schema is missing its top node type
('doc')`, then `TypeError: undefined is not a function` in `long` and in
`highlight`. The official runner never listens for uncaught errors (it has no
`onerror` handler), so a throwing click listener cannot fail a step: the step
times the throw and the suite answers OK.

So the honest count is **17 of 20 suites do real work**, 2 answer OK without
doing any, and 1 fails. A full score needs 20 of 20 that work. The check is
repeatable: a probe that hooks `_recordTestResults` and reads
`document.querySelector('iframe').contentDocument` at each step shows the same
63/61 nodes. `React-Stockcharts-SVG`'s failure is separate and real.

Speed is still the second problem, not the first: `TodoMVC-Lit-Complex-DOM`
64.9 s and `Perf-Dashboard` 40.1 s are orders of magnitude away from Chrome.
Speed has its own gate (plan step 6) and no figure here is a speed claim.

## 2026-12-10 (second run) — a page error now fails a suite: 14 of 20 answer OK

The previous section ended on a hole: the harness counted a suite as OK when
the runner recorded its steps, even when the step's own click listener threw,
so `Editor-CodeMirror` and `Editor-TipTap` answered OK after doing nothing.
That hole is closed in `swiftforge_bench::suite_verdict`, which now reads three
facts the official runner never checks:

- an uncaught page error in the captured console (`[uncaught] …`, written by
  `Context::report_error`) fails the suite; the line repeats up to three of
  them and counts the rest;
- the recorded step count is printed against the suite's own declaration —
  `tests=N/expected`, from `tests:` in `resources/tests.mjs` times the
  iterations — and a short count fails;
- the earlier rules stay: no recorded test is a failure, an unfinished runner
  is a failure, a skipped suite is not coverage, and there is no score without
  20 of 20.

Tests: `rust/crates/swiftforge-bench/tests/speedometer_reporting.rs` —
`a_step_whose_listener_throws_is_not_a_pass` (a synthetic button whose click
listener throws, driven through `InteractivePage::dispatch`) and
`a_suite_that_records_fewer_steps_than_it_declares_is_not_a_pass`. Both failed
before the change and pass after it.

Command:

```
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

Debug `cargo test` profile, macOS, 10 CPUs, 1 iteration, whole run 262.9 s.
Mirror `/tmp/speedo` (Speedometer 3.1, `release/3.1`), unmodified
`benchmark-runner.mjs`. **The tree was not clean and the machine was busy**: the
engine under test carried uncommitted work from other streams in the same
checkout, and other cargo builds ran during this run. The verdicts below are
what this run measured; the **totals are not comparable** with the previous
section — jQuery at 22.7 s here against 7.6 s there is load, not a regression.

| # | Suite | Result | Total (ms) | Subtests |
|---:|---|---|---:|---:|
| 1 | TodoMVC-JavaScript-ES5 | OK | 2337.186 | 3/3 |
| 2 | TodoMVC-JavaScript-ES6-Webpack-Complex-DOM | OK | 2986.996 | 3/3 |
| 3 | TodoMVC-WebComponents | OK | 7368.088 | 3/3 |
| 4 | TodoMVC-React-Complex-DOM | OK | 15045.474 | 3/3 |
| 5 | TodoMVC-React-Redux | FAIL | — | 3/3 |
| 6 | TodoMVC-Backbone | OK | 2045.701 | 3/3 |
| 7 | TodoMVC-Angular-Complex-DOM | OK | 3604.280 | 3/3 |
| 8 | TodoMVC-Vue | OK | 1944.473 | 3/3 |
| 9 | TodoMVC-jQuery | OK | 22730.755 | 3/3 |
| 10 | TodoMVC-Preact-Complex-DOM | OK | 448.709 | 3/3 |
| 11 | TodoMVC-Svelte-Complex-DOM | OK | 309.536 | 3/3 |
| 12 | TodoMVC-Lit-Complex-DOM | OK | 70006.611 | 3/3 |
| 13 | NewsSite-Next | OK | 5722.417 | 3/3 |
| 14 | NewsSite-Nuxt | OK | 1214.413 | 3/3 |
| 15 | Editor-CodeMirror | FAIL | — | 2/2 |
| 16 | Editor-TipTap | FAIL | — | 2/2 |
| 17 | Charts-observable-plot | FAIL | — | 3/3 |
| 18 | Charts-chartjs | OK | 3879.563 | 3/3 |
| 19 | React-Stockcharts-SVG | FAIL | — | 3/3 |
| 20 | Perf-Dashboard | FAIL | — | 3/3 |

Every suite recorded the steps it declared, so the count rule fired on nothing
this run. That is the point of printing it: the line says `2/2` for the editors,
where the earlier note guessed "2 of 3".

**Why each failure failed**, in the harness's own words:

- `Editor-CodeMirror` — three uncaught click listeners: `hasFocus` inside
  `InputState`/`EditorView` (bundle line 9913) and `long`/`highlight` (lines
  21897, 21887), all `TypeError: undefined is not a function`. The page's own
  click listener is what calls into the editor view that throws.
- `Editor-TipTap` — `Schema is missing its top node type ('doc')` from `long`,
  then `undefined is not a function` from `long` and from `highlight`.
- `TodoMVC-React-Redux` — 100 uncaught `click listener: undefined is not a
  function` at bundle line 2, all at the same offset. It recorded 3/3 and this
  section no longer counts it as a pass.
- `Charts-observable-plot` — five uncaught listener errors: `duplicate key` and
  `Please prepare the data first.`. The suite records 3/3 and draws a chart;
  its listeners still throw.
- `React-Stockcharts-SVG` — 3/3 this run (it recorded 1 of 3 in the previous
  section) plus one uncaught `TypeError: undefined is not a function` inside
  `readMutation`/`processRecords` (line 9162). The failure changed shape; it is
  still real.
- `Perf-Dashboard` — 84 uncaught promise rejections, all `Uncaught (in promise)
  undefined`. Its 20 `[assert] Assertion failed` lines are `console.assert`
  output and are not what fails it.

**No full score is claimed**: 14 of 20 suites answer OK, six do not, and the
official geomean needs all 20. Three suites that the previous section counted as
OK (`React-Redux`, `observable-plot`, `Perf-Dashboard`) are now red for errors
their pages raised all along; that is a corrected count, not a new regression.
The two editor suites are red for the reason the previous section named.

## 2026-12-10 (third run) — the same 14 of 20, on a quiet tree

Why a third run: the second run's verdicts were trustworthy, its timings were
not, because other cargo builds ran while it measured (jQuery answered 22.7 s
there and 7.5 s here, on the same code). This run is the comparable one — no
other build ran — and the sources are pinned so a later reader can tell whether
the tree moved:

- `git rev-parse HEAD` = `37c83eaf61d9b5466b2e53295ad9a6577f1c0a73`.
- The checkout is **not clean in git terms**: 151 modified or untracked entries,
the uncommitted work of the streams that ran in this checkout. Nothing was
committed for this run and nothing was reverted.
- Digest of `rust/crates`, `macos` and `scripts` (concatenated, sorted, SHA-256)
= `b4e4b3cdb1bc88e7f5f8663bf5a9c4fde5bca51c3549e0709af52506174b6a3a`. A run
with a different digest took a different engine and is not comparable.
- Rust 1.97.1, macOS, 10 CPUs, 1 iteration, debug `cargo test` profile, started
2026-12-10T01:43:45Z and ended 01:47:06Z; the test reports 196.12 s.

Command:

```
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

| # | Suite | Result | Total (ms) | Subtests |
|---:|---|---|---:|---:|
| 1 | TodoMVC-JavaScript-ES5 | OK | 2264.557 | 3/3 |
| 2 | TodoMVC-JavaScript-ES6-Webpack-Complex-DOM | OK | 2905.067 | 3/3 |
| 3 | TodoMVC-WebComponents | OK | 7172.524 | 3/3 |
| 4 | TodoMVC-React-Complex-DOM | OK | 13359.570 | 3/3 |
| 5 | TodoMVC-React-Redux | FAIL | — | 3/3 |
| 6 | TodoMVC-Backbone | OK | 1843.188 | 3/3 |
| 7 | TodoMVC-Angular-Complex-DOM | OK | 3310.866 | 3/3 |
| 8 | TodoMVC-Vue | OK | 1780.849 | 3/3 |
| 9 | TodoMVC-jQuery | OK | 7515.861 | 3/3 |
| 10 | TodoMVC-Preact-Complex-DOM | OK | 334.468 | 3/3 |
| 11 | TodoMVC-Svelte-Complex-DOM | OK | 232.699 | 3/3 |
| 12 | TodoMVC-Lit-Complex-DOM | OK | 59464.173 | 3/3 |
| 13 | NewsSite-Next | OK | 4919.322 | 3/3 |
| 14 | NewsSite-Nuxt | OK | 817.658 | 3/3 |
| 15 | Editor-CodeMirror | FAIL | — | 2/2 |
| 16 | Editor-TipTap | FAIL | — | 2/2 |
| 17 | Charts-observable-plot | FAIL | — | 3/3 |
| 18 | Charts-chartjs | OK | 3229.938 | 3/3 |
| 19 | React-Stockcharts-SVG | FAIL | — | 3/3 |
| 20 | Perf-Dashboard | FAIL | — | 3/3 |

Every suite recorded the steps it declares, so the count rule fired on nothing:
the two editor suites have two steps, not three, and print `2/2`.

**Why each failure failed**, in the harness's own words:

- `TodoMVC-React-Redux` — 100 uncaught `click listener: undefined is not a
  function` at the same line and offset (module line 2, offset 19790), printed as
  three lines plus 97 more. It records 3/3, so only the error rule catches it.
- `Editor-CodeMirror` — three uncaught click listeners, all `TypeError:
  undefined is not a function`: `hasFocus` inside `InputState`/`EditorView`
  (line 9913), then the page's own `long` (21897) and `highlight` (21887).
- `Editor-TipTap` — `Schema is missing its top node type ('doc')`, then
  `undefined is not a function` from `long` (line 16347) and `highlight`
  (16337).
- `Charts-observable-plot` — five uncaught listener errors: `duplicate key` and
  `Please prepare the data first.`. It records 3/3 and draws.
- `React-Stockcharts-SVG` — one uncaught `TypeError: undefined is not a
  function` inside `readMutation`/`processRecords` (line 9162).
- `Perf-Dashboard` — 84 uncaught promise rejections, all `Uncaught (in promise)
  undefined`. Its 20 `[assert] Assertion failed` lines are `console.assert`
  output and are not the failure.

**No full score is claimed**: 14 of 20 answer OK and the official geomean needs
all 20. The verdicts match the second run suite for suite; only the timings
moved (Lit 59.5 s here against 70.0 s, jQuery 7.5 s against 22.7 s, Perf-Dashboard
42.9 s of wall time). Speed is still a separate problem with its own gate: Lit
at 59.5 s and Perf-Dashboard at 42.9 s are orders of magnitude from Chrome, and
no figure in this section is a speed claim.

## 2026-12-10 (fourth run) — same 14 of 20, and `tests=N` never reads as a zero

Why a fourth run: the third run pinned a tree that git called dirty (151
entries). Someone committed that work as `a09a073`, so the same verdicts are
worth checking on a tree git can name. One change came with this run:
`SuiteReport::line` now prints `tests=3/?` when the suite's declaration could
not be read, instead of `tests=3/0`, which read as "the suite declares no step".
Test: `an_unreadable_declaration_prints_a_question_mark_not_a_zero`.

- `git rev-parse HEAD` = `a09a0735a63f2a5095015f3d693b48aa83060922`.
- Two modified files, both this stream's:
  `rust/crates/swiftforge-bench/src/reporting.rs`,
  `rust/crates/swiftforge-bench/tests/speedometer_reporting.rs`.
- Digest of `rust/crates`, `macos` and `scripts` (concatenated, sorted, SHA-256)
  = `02e2bcc2aa233e17738b9958f871833f3206ba4d32d57cf9e1aa67bb50186543`.
- Rust 1.97.1, macOS, 10 CPUs, 1 iteration, debug `cargo test` profile, started
  2026-12-10T02:14:26Z, ended 02:17:25Z; the test reports 177.18 s.
- Other streams work in this same checkout and may build while this ran, so the
  totals are indicative, not a claim. They sit in the third run's band (jQuery
  6.8 s against 7.5 s, Lit 53.3 s against 59.5 s).

Command:

```
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

| # | Suite | Result | Total (ms) | Subtests |
|---:|---|---|---:|---|
| 1 | TodoMVC-JavaScript-ES5 | OK | 2223.534 | 3/3 |
| 2 | TodoMVC-JavaScript-ES6-Webpack-Complex-DOM | OK | 2878.026 | 3/3 |
| 3 | TodoMVC-WebComponents | OK | 6580.611 | 3/3 |
| 4 | TodoMVC-React-Complex-DOM | OK | 11913.350 | 3/3 |
| 5 | TodoMVC-React-Redux | FAIL | — | 3/3 |
| 6 | TodoMVC-Backbone | OK | 1638.467 | 3/3 |
| 7 | TodoMVC-Angular-Complex-DOM | OK | 3045.435 | 3/3 |
| 8 | TodoMVC-Vue | OK | 1620.282 | 3/3 |
| 9 | TodoMVC-jQuery | OK | 6757.705 | 3/3 |
| 10 | TodoMVC-Preact-Complex-DOM | OK | 306.249 | 3/3 |
| 11 | TodoMVC-Svelte-Complex-DOM | OK | 209.127 | 3/3 |
| 12 | TodoMVC-Lit-Complex-DOM | OK | 53313.056 | 3/3 |
| 13 | NewsSite-Next | OK | 4412.436 | 3/3 |
| 14 | NewsSite-Nuxt | OK | 756.477 | 3/3 |
| 15 | Editor-CodeMirror | FAIL | — | 2/2 |
| 16 | Editor-TipTap | FAIL | — | 2/2 |
| 17 | Charts-observable-plot | FAIL | — | 3/3 |
| 18 | Charts-chartjs | OK | 2963.571 | 3/3 |
| 19 | React-Stockcharts-SVG | FAIL | — | 3/3 |
| 20 | Perf-Dashboard | FAIL | — | 3/3 |

Every suite recorded the steps it declares, so the count rule fired on nothing
again; the two editor suites print `2/2`, because they have two steps.

**Why each failure failed**, in the harness's own words:

- `TodoMVC-React-Redux` — 100 uncaught `click listener: undefined is not a
  function` at module line 2 offset 19790, printed as three plus 97 more. It
  records 3/3, so only the error rule catches it.
- `Editor-CodeMirror` — three uncaught click listeners, all `TypeError:
  undefined is not a function`: `hasFocus` inside `InputState`/`EditorView`
  (line 9913), then the page's own `long` (21897) and `highlight` (21887).
- `Editor-TipTap` — `Schema is missing its top node type ('doc')`, then
  `undefined is not a function` from `long` (line 16347) and `highlight`
  (16337).
- `Charts-observable-plot` — five uncaught listener errors: `duplicate key` and
  `Please prepare the data first.`. It records 3/3 and draws.
- `React-Stockcharts-SVG` — one uncaught `TypeError: undefined is not a
  function` inside `readMutation`/`processRecords` (line 9162).
- `Perf-Dashboard` — 84 uncaught promise rejections, all `Uncaught (in promise)
  undefined`. Its `[assert] Assertion failed` lines are `console.assert`
  output and are not the failure.

**No full score is claimed**: 14 of 20 answer OK and the official geomean needs
all 20. The verdicts match the second and third runs suite for suite; the six
suites still red are the same six, each with the error text quoted above. A
skipped suite is still not coverage and no
threshold turns a partly-run suite green. Speed remains a separate gate: Lit at
53.3 s is orders of magnitude from Chrome, and no figure here is a speed claim.
