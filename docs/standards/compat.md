# M6 — Framework compatibility matrix

These are **engine-capability probes**, not the frameworks themselves. No
framework or browser engine is embedded in SwiftForge. Each capability is a real
workload executed through the same engine used for browsing
(`swiftforge-test-support/tests/compat.rs`). A capability "passes" only if the
script runs without error and yields a truthy result.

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
| addEventListener registration | all | ✅ |
| Function-as-component (returns node) | React/Preact | ✅ |
| Promise.then render | Vue/React effects | ✅ |
| JSON.stringify state | all | ✅ |
| Template literals | Lit/Svelte | ✅ |
| `typeof` operator | all | ✅ |
| String.prototype.indexOf | all | ✅ |

## Documented gaps (required by some frameworks, not yet implemented)

| Gap | Blocks |
|---|---|
| Proxy / Reflect | Vue 3 reactivity |
| WeakMap / WeakSet / Symbol | various |
| Custom Elements (`customElements`) | Web Components |
| Shadow DOM (`attachShadow`) | Web Components / Lit |
| `requestAnimationFrame` | animation loops |
| Real async suspension (await pending) | async data flows |
| Child/sibling/attribute selectors, SVG | component styling |

## Per-framework notes

- **React / Preact**: function components, hooks-as-closures, and DOM building
  work as patterns; a real React bundle additionally needs Proxy-free paths but
  uses `Symbol`, `WeakMap`, and scheduler APIs that are gaps.
- **Vue**: Options API patterns work; Composition API reactivity needs Proxy (gap).
- **Svelte / Lit**: template-literal + DOM building works; Lit needs Shadow DOM
  and Custom Elements (gaps).
- **jQuery**: DOM query by id/class works; full selector engine is a gap.
- **Web Components**: blocked on Custom Elements + Shadow DOM (gaps).

## Reproducing

```sh
cargo test -p swiftforge-test-support --test compat -- --nocapture
```

The test prints `[PASS]/[FAIL]` per capability and fails if any regress.
Compatibility claims are limited to what the probes verify; gaps are explicit.