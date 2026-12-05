# M6 — Framework compatibility matrix

These are **engine-capability probes**, not the frameworks themselves. No
framework or browser engine is embedded in SwiftForge. Each capability is a real
workload executed through the same engine used for browsing
(`swiftforge-test-support/tests/compat.rs`). A capability "passes" only if the
script runs without error and yields a truthy result.

Beyond the probes, two real applications run unmodified through the engine:

- **Croissant** (React 19 + TanStack Start): home/contact/explore/stack render
  real content (see `STREAMING_HYDRATION_STATUS.md`,
  `swiftforge-bench/tests/croissant_render.rs`).
- **Speedometer 3.1**: the real `BenchmarkRunner` executes; 3 of 20 non-disabled
  suites complete (TodoMVC-JavaScript-ES5, ES6-Webpack-Complex-DOM,
  WebComponents). No full score is claimed.

## Capability matrix (tested against the current engine)

| Capability | Used by | Status |
|---|---|---|
| createElement + appendChild | all | ✅ |
| textContent get/set | all | ✅ |
| setAttribute / getAttribute | all | ✅ |
| classList add/remove/contains | all | ✅ |
| Object property assign (spread pattern) | React/Vue | ✅ |
| Array build via loop + push/join | all | ✅ |
| Closures for state | all | ✅ |
| addEventListener registration + bubbling | all | ✅ |
| Function-as-component (returns node) | React/Preact | ✅ |
| Promise.then render | Vue/React effects | ✅ |
| async/await over timers/rAF | frameworks, harness | ⚠️ pumps the event loop until settlement |
| JSON.stringify state | all | ✅ |
| Template literals | Lit/Svelte | ✅ |
| `typeof` operator | all | ✅ |
| String.prototype.indexOf | all | ✅ |
| `querySelector` / `querySelectorAll` (type, class, id, attributes, descendant, child, sibling) | all | ✅ |
| `getElementById`, `matches`, `closest` | all | ✅ |
| `innerHTML` / `outerHTML` | all | ✅ |
| Shadow DOM (`attachShadow`, `shadowRoot`, template content) | Web Components / Lit | ✅ |
| Custom Elements (`customElements.define`, upgrade, `connectedCallback`) | Web Components / Lit | ✅ |
| `requestAnimationFrame` + cancellation | animation loops | ✅ |
| ES modules + dynamic `import()` | modern bundles | ✅ |
| `Proxy` / `Reflect` | Vue 3 reactivity, TanStack Query | ⚠️ Proxy is a passthrough without traps |
| `Symbol`, `WeakMap`, `WeakSet` | React, misc | ⚠️ Symbols real; weak collections are thin host objects |
| `fetch` + `Headers`/`Response` | apps, RPC | ✅ |
| `localStorage` / `sessionStorage` (quota) | apps | ✅ |
| MutationObserver | frameworks | ✅ |
| Selection / caret / `contenteditable` | editors | ❌ |
| Canvas / WebGL | charts, drawing | ❌ |
| `IntersectionObserver` / `ResizeObserver` | lazy-load, responsive | ❌ |

## Documented gaps (required by some frameworks, not yet implemented)

| Gap | Blocks |
|---|---|
| Real `Proxy` traps (`get`/`set`/`ownKeys`) | Vue 3 fine-grained reactivity; some state managers |
| Selection, `Range`, `contenteditable` | editors (CodeMirror, TipTap), any text editing |
| Canvas 2D / WebGL | chart libraries, games, design tools |
| `IntersectionObserver` / `ResizeObserver` | image lazy-loading, virtualized lists |
| `Intl` (real) | localized dates/numbers, some UI libraries |
| GC | long-running pages, tab stability |
| CSS transitions and `z-index`/stacking | animated/modal UI |
| `object-fit`, `filter`, `backdrop-filter` | image/video layouts, modern design systems |

## Per-framework notes

- **React 19 / TanStack Start**: the real Croissant app renders; the remaining
  known issue is the client-side `/` → `/en` redirect re-render using stale
  matches (`STREAMING_HYDRATION_STATUS.md`).
- **Preact / React-Redux**: bundles still hit parser/DOM gaps (documented by the
  Speedometer runner per suite).
- **Vue**: Options API patterns work; Composition API reactivity needs real
  `Proxy` traps (gap).
- **Svelte / Lit**: template + DOM building works; custom elements and shadow
  DOM are implemented, so Lit suites are no longer blocked on the DOM layer.
- **jQuery**: bundles load against a minimal stub; a full selector engine and
  the jQuery API surface are not provided.
- **Web Components**: TodoMVC-WebComponents is one of the three suites that
  completes.

## Reproducing

```sh
cargo test -p swiftforge-test-support --test compat -- --nocapture
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture   # needs /tmp/speedo
```

The probe test prints `[PASS]/[FAIL]` per capability and fails if any regress.
The Speedometer tests skip with a notice when the official mirror is absent.
Compatibility claims are limited to what these tests verify; gaps are explicit.
