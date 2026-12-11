# Streaming Hydration — Status Summary

> Snapshot of the work finished 2026-12-02. Later engine work is in
> `docs/handoff/README.md` and `docs/performance/speedometer-run.md`.

## TL;DR

The Croissant app (React 19 + TanStack Start) now **renders real content** inside the
SwiftForge JS engine — no hang, no ErrorBoundary fallback.

- **Home page** (`https://www.croissantlabs.com/en`): `display_items=131, text_runs=88`
  — "CroissantLabs", "Featured apps", "Explore the suite", "100%", "1h ago", project
  descriptions, etc.
- **Contact / Explore / Stack** (`/en/contact`, `/en/explore`, `/en/stack`):
  `display_items=25, text_runs=18` — "Direct email", "Let's talk product", "Studio", …
- **Bare `/` redirect** (`/` → `/en` via a client `<Navigate>`): still blank — the
  router state updates to `/en` but the re-render uses **stale `/` matches**. This is
  the one remaining issue (see below). The macOS app starts at `/en` to avoid it.

## What's Working

| Component | Status |
|-----------|--------|
| Entry module evaluated **exactly once** (no double `hydrateRoot`) | ✅ |
| Dynamic `import()` of code-split route chunks resolves | ✅ |
| `let`/`const` for-loop init is block-scoped (no leak) | ✅ |
| Fetch `Headers` / `Response` globals (`new`, `instanceof`) | ✅ |
| Optional call with spread args (`e?.(...n)`) parses | ✅ |
| `window.location` set to the page URL; fetch resolves against the origin | ✅ |
| Array callback methods pass the array as the 3rd callback arg | ✅ |
| `Object.prototype.hasOwnProperty.call(o, k)` checks `o` (`this`) | ✅ |
| String / Boolean primitives have `toString` / `valueOf` | ✅ |
| Global `Proxy` (passthrough) + `Reflect` | ✅ |
| Native constructors (`new Date()`) get a fresh `this`; Date links to `Date.prototype` | ✅ |
| TanStack Router matches `/` → `/en`, load completes (`idle`) | ✅ |
| React error #423 (empty SSR shell → client render) | expected, recoverable |
| Home / contact / explore / stack render real content | ✅ |

## Engine bugs fixed (all committed)

1. **Entry module evaluated twice** (`65e81ad`). `run_module` ran the entry chunk in
   the global scope with no module cache, then a route bundle's `import` of the same URL
   re-evaluated it → two `hydrateRoot` calls → React #423.
   - Fix: `run_module` evaluates through `eval_module_cached_url` (module scope + cache).
     Files: `swiftforge-page/src/interactive.rs`, `swiftforge-webapi/src/eventloop.rs`,
     `swiftforge-js/src/runtime/modules.rs`.

2. **Dynamic import couldn't resolve during deferred render** (`65e81ad`). React's
   scheduler defers rendering (via `setTimeout`), so a lazy chunk's `import('./route-*.js')`
   ran with `current_module` restored to `None`.
   - Fix: `last_module` fallback in `resolve_specifier` + `resolve_origin` for absolute-path
     specs. Files: `swiftforge-js/src/runtime.rs`, `runtime/modules.rs`.

3. **`let`/`const` for-loop init leaked past the loop** (`65e81ad`). A C-style
   `for (let i = 0; ...; i++)` desugared into a `NoScopeBlock`, so `let i` shadowed an
   outer binding. In TanStack's `Gt` the counter `i` clobbered a function parameter → the
   router load rejected → infinite retry → hang.
   - Fix: wrap a lexical for-init in a real `Block` scope. Files:
     `swiftforge-js/src/parser.rs`, `runtime.rs`. Test: `tests/for_let_scope.rs`.

4. **Missing Fetch `Headers` / `Response` globals** (`65e81ad`). The server-function RPC
   and redirect handling do `new Response(...)` and `x instanceof Response`.
   - Fix: added `Headers` and `Response` with the ctor `.prototype` in the proto chain so
     `instanceof` works. File: `swiftforge-js/src/runtime/builtins.rs`.

5. **Optional call with spread args failed to parse** (`65e81ad`). `e?.(...n)` threw a
   `SyntaxError`, blocking the home route bundle parse. File: `swiftforge-js/src/parser.rs`.

6. **`window.location` / fetch origin** (`fc320bd`). `window.location` was not set to the
   page URL and relative `fetch()` did not resolve against the origin.
   - Fix: `set_page_url` + `resolve_against`. Files: `swiftforge-webapi/src/context.rs`,
     `swiftforge-page/src/interactive.rs` / `navigation.rs`.

7. **Array callback methods omitted the array (3rd) argument** (`efed00c`).
   `forEach`/`map`/`filter`/`find`/`findIndex`/`some`/`every`/`reduce` passed only
   `(element, index)`; the callback's 3rd arg (the array) was `undefined`, so
   `n.indexOf(e)` threw. File: `swiftforge-js/src/runtime/member.rs`.

8. **`Object.prototype.hasOwnProperty.call(o, k)` used the wrong receiver**
   (`efed00c`). It checked the object the method was *accessed on* (`Object.prototype`)
   instead of `this` (`o`), so `React.createElement` dropped all config (icons rendered
   with no `iconNode`). File: `swiftforge-js/src/runtime/member.rs`.

9. **String / Boolean primitives lacked `toString` / `valueOf`** (`efed00c`). Only
   `Number` had them; `i.toString()` on a string prop threw. File:
   `swiftforge-js/src/runtime/member.rs`.

10. **Missing `Proxy` / `Reflect` globals; native constructors broken** (`93f8c22`).
    TanStack Query's `trackResult` does `new Proxy(...)` → "Proxy is not defined".
    `construct()` treated native constructors as plain calls, so `new Date()` returned
    the date **string** and `.getTime()` threw; Date instances were not linked to
    `Date.prototype`.
    - Fix: added `Proxy` (passthrough) + `Reflect`; `construct()` now creates a fresh
      `this` for native constructors and follows `[[Construct]]`; Date instances link to
      `Date.prototype`. Files: `swiftforge-webapi/src/context.rs`,
      `swiftforge-js/src/runtime/calls.rs`, `runtime/builtins.rs`.

## The remaining issue — bare `/` redirect

The `/` route's component is a client `<Navigate to="/{-$locale}" replace>` that calls
`navigate('/en')` from a `useLayoutEffect`. After it runs:

- `router.stores.location` and `router.stores.matches` are `/en` (correct), but
- the committed React tree still renders the stale `/` Match (`KU=2`, `OU=2` — the
  concurrent renders run, but with the old `match` prop / memoized Match bailing).

Navigating directly to `/en` renders perfectly, so this is isolated to the
client-side redirect re-render (a store/subscription memoization timing issue), not the
engine work loop (which completes normally — `completeWork` runs, `pendingLanes` clears).

## Test harness

- `rust/crates/swiftforge-bench/tests/croissant_render.rs` — fully offline; loads the
  croissant shell from `/tmp/croissant` (fixtures via `scripts/fetch-croissant.sh`).
  Run: `cargo test -p swiftforge-bench --test croissant_render -- --nocapture`
- `rust/crates/swiftforge-bench/tests/croissant_live.rs` — live network probe against
  `https://www.croissantlabs.com/` (ignored by default).
  Run: `cargo test -p swiftforge-bench --test croissant_live -- --ignored --nocapture`

### Debug instrumentation (all env-gated, off by default)

- `SF_DEBUG_ERRSTACK=all` — JS call stack at every `new Error(...)`.
- `SF_DEBUG_THROW=1` / `SF_DEBUG_THROW2=1` — user-function `throw` (all / undefined-null).
- `SF_DEBUG_CATCH=1` — caught `undefined`/`null` with stack.
- `SF_DEBUG_REJECT=1` — promise rejections with `undefined`/`null`.
- `SF_DEBUG_AWAIT=1` — await enter/fulfilled/rejected/give-up with stack + module.
- `SF_DEBUG_IMPORT=1` — dynamic `import()` spec/resolution/found.
- `SF_DEBUG_MODLOG=1` — module-cache eval/hit and `RUN_MODULE`.
- `SF_DEBUG_FETCH=1` — `fetch()` URLs.
- `SF_DEBUG_CALL=1` — `NOTFN` (callee non-function) + offset + stack.
- `SF_DEBUG_ENTER=<name>` / `SF_DEBUG_RETUNDEF=1` — function enter/return-undefined.
- `SF_DEBUG_GDSFE=1` — `getDerivedStateFromError` args (error boundary).
- `SF_DEBUG_OE=1` / `SF_DEBUG_ICON=1` — `Oe` props / icon renders.

## Suggested next steps

1. **Fix the bare `/` redirect re-render** — make the post-`navigate` render pick up the
   new `/en` matches (the memoized `Match`/`useSyncExternalStore` snapshot is stale).
2. **Visual verification** in the macOS app (the test harness confirms the DOM; confirm
   the SwiftForge window paints).
3. **Refresh `docs/plans/streaming-hydration.md`** to mark the phases complete.