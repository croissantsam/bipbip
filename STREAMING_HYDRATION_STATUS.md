# Streaming Hydration Phase 2 - Status Summary

## TL;DR

The Croissant (React 19 + TanStack Start) app now **renders without hanging**.
The router initializes, matches `/`, redirects to `/en` (locale), runs the home
route's server-function loader to completion (status `idle`), and React paints
content. The home page shows the ErrorBoundary fallback ("Something went wrong!")
because its data (GitHub activities) comes from a TanStack Start **server
function** that has no server to reach fully offline — a fundamental offline
limitation, not a hang.

## What's Working

| Component | Status |
|-----------|--------|
| Entry module evaluated **exactly once** (no double `hydrateRoot`) | ✅ |
| Dynamic `import()` of code-split route chunks resolves | ✅ |
| `let`/`const` for-loop init is block-scoped (no leak) | ✅ |
| Fetch `Headers` / `Response` globals (`new`, `instanceof`) | ✅ |
| Optional call with spread args (`e?.(...n)`) parses | ✅ |
| TanStack Router matches `/` → `/en`, load completes (`idle`) | ✅ |
| Locale redirect `/` → `/en` | ✅ |
| React error #423 (empty SSR shell → client render) | expected |
| ErrorBoundary paints graceful fallback offline | ✅ |

## Engine bugs fixed this session

1. **Entry module evaluated twice.** `run_module` ran the entry chunk via
   `interp.run` in the *global* scope with no module cache, then a route
   bundle's `import` of the same URL re-evaluated it via `eval_module_cached`
   in a *module* scope → two `hydrateRoot` calls → React #423.
   - Fix: `run_module` evaluates through `eval_module_cached_url`
     (module scope + cache). Files: `swiftforge-page/src/interactive.rs`,
     `swiftforge-webapi/src/eventloop.rs`, `swiftforge-js/src/runtime/modules.rs`.

2. **Dynamic import couldn't resolve during deferred render.** React's scheduler
   defers rendering (via `setTimeout`), so a lazy route chunk's
   `import('./route-*.js')` ran with `current_module` restored to `None`.
   - Fix: `last_module` fallback in `resolve_specifier` + `resolve_origin` for
     absolute-path specs. Files: `swiftforge-js/src/runtime.rs`, `runtime/modules.rs`.

3. **`let`/`const` for-loop init leaked past the loop.** A C-style
   `for (let i = 0; ...; i++)` desugared to `init; while(...){...}` in a
   `NoScopeBlock` (no scope), so `let i` shadowed an outer binding of the same
   name. In TanStack's `Gt`, the loop counter `i` clobbered the parameter `i`
   (a function), so `i()` threw "3 is not a function" and the router load
   rejected → infinite retry → hang.
   - Fix: wrap a lexical for-init in a real `Block` scope; `is_loop_stmt`
     recognises `Block`-wrapped loops. Files: `swiftforge-js/src/parser.rs`,
     `runtime.rs`. Regression test: `tests/for_let_scope.rs`.

4. **Missing Fetch `Headers` / `Response` globals.** The server-function RPC and
   redirect handling do `new Response(null, {status, headers})` and
   `x instanceof Response` / `x instanceof Headers` → "Response is not defined".
   - Fix: added `Headers` (case-insensitive get/set/has/append/delete/entries/
     keys/values/forEach) and `Response` (status/statusText/ok/headers/url/
     text()/json()), with the ctor `.prototype` in the proto chain so `instanceof`
     works. File: `swiftforge-js/src/runtime/builtins.rs`.

5. **Optional call with spread args failed to parse.** `e?.(...n)` threw
   `SyntaxError` (optional-call arg parser didn't handle `Spread`), blocking the
   home route bundle parse. File: `swiftforge-js/src/parser.rs`.

## The remaining limitation (offline, not a hang)

The home index route's loader is a TanStack Start **server function**:

```js
var Ys = re('/{-$locale}/(home)/')({
  loader: async () => ({ activities: await Gs() }),   // Gs = server function
  ...
});
```

`Gs()` runs the RPC client (`Bs` → `Us.client` → `Xi` → `fetch('/_serverFn/...')`).
Offline there is no server, so the RPC resolves with no serialized data and
`Gs()` returns `undefined`. The home component then calls
`useQuery({ initialData: activities && activities.length > 0 ? activities : void 0 })`;
with `activities === undefined` the query has no data, and TanStack Query's
`if (shouldThrow) throw result.error` throws that `undefined`, which the
ErrorBoundary catches and renders as "Something went wrong!".

The real site streams this data via SSR; the static shell fixture contains only
the pre-stream Suspense markers, so React must client-render and the client
loader needs the server. This is a **fundamental offline limitation**.

## Test harness

`rust/crates/swiftforge-bench/tests/croissant_render.rs` — fully offline, loads
the croissant shell from `/tmp/croissant` (fixtures via
`scripts/fetch-croissant.sh`).

Run: `cargo test -p swiftforge-bench --test croissant_render -- --nocapture`

### Debug instrumentation (all env-gated, off by default)

- `SF_DEBUG_ERRSTACK=all` — JS call stack at every `new Error(...)`.
- `SF_DEBUG_THROW=1` — every user-function `throw` with value + stack.
- `SF_DEBUG_REJECT=1` — promise rejections with `undefined`/`null`.
- `SF_DEBUG_AWAIT=1` — await enter/fulfilled/rejected/give-up with stack + module.
- `SF_DEBUG_IMPORT=1` — dynamic `import()` spec/resolution/found.
- `SF_DEBUG_MODLOG=1` — module-cache eval/hit and `RUN_MODULE`.
- `SF_DEBUG_FETCH=1` — `fetch()` URLs.

## Suggested next steps

1. **Provide the streamed SSR content** in the fixture so React hydrates the
   activities data directly (no client server-function call).
2. **Serve the TanStack Start server function** (`/_serverFn/<hash>`) with a
   valid serialized empty/`[]` activities payload so the client query succeeds.
3. **Test a route that needs no server data** (e.g. `/en/contact`,
   `/en/explore`) to validate the full render path without the RPC data limit.