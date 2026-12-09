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
- **Speedometer 3.1**: the real `BenchmarkRunner` executes; 6 of 20 non-disabled
  suites complete (TodoMVC-JavaScript-ES5, ES6-Webpack-Complex-DOM, Backbone,
  jQuery, Editor-TipTap, Charts-observable-plot). No full score is claimed.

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
| `Reflect` (`get`, `set`, `has`, `ownKeys`, `deleteProperty`, `apply`, `construct`, `defineProperty`) | Vue 3 / TanStack Query internals | ✅ real, each method over the engine's own member access (see `js.md`) |
| `Proxy` (`get`, `set`, `has`, `deleteProperty`, `ownKeys`, `apply`, `construct`) | Vue 3 reactivity, TanStack Query | ✅ real traps, with a trap-less operation forwarded to the target (see `js.md`) |
| `Symbol`, `WeakMap`, `WeakSet` | React, misc | ✅ Symbols real; `WeakMap`/`WeakSet` store real entries with identity keys (held strongly — no observable GC; see `js.md`) |
| `fetch` + `Headers`/`Response` | apps, RPC | ✅ |
| `localStorage` / `sessionStorage` (quota) | apps | ✅ |
| MutationObserver | frameworks | ✅ |
| `Range` / `Selection` (`createRange`, `getSelection`) | text extraction, copy handlers | ✅ real boundary points over the DOM, text between them in document order (`selection.rs`; see `js.md`). No rects, no editing |
| Caret in a text control, `contenteditable` | editors | ❌ |
| `Canvas` 2D (`getContext("2d")`, `fillRect`/`strokeRect`/`clearRect`, paths with `moveTo`/`lineTo`/`quadraticCurveTo`/`bezierCurveTo`/`arc`/`ellipse`/`rect`/`closePath`, `fill`/`stroke`/`clip`, `save`/`restore`, translate/scale/rotate, `drawImage`, `getImageData`/`putImageData`/`createImageData`) | charts, drawing, games | ✅ real pixels, drawn by the element's own context and painted inside its box (`swiftforge-page/tests/canvas.rs::a_filled_rect_reaches_the_page_pixels`, `draw_image_copies_the_source_pixels`, `swiftforge-webapi/tests/canvas_context.rs::get_context_2d_returns_a_context_and_an_unknown_type_returns_null`, `a_drawn_rect_reads_back_through_get_image_data`, `a_stroked_rect_paints_its_outline_and_not_its_inside`, `clear_rect_erases_what_was_drawn`, `a_filled_path_covers_its_polygon`, `a_stroked_path_paints_its_segments`, `a_closed_path_strokes_its_outline`, `arc_and_ellipse_draw_curves`, `save_and_restore_put_the_style_back`, `translate_scale_and_rotate_move_the_drawing`, `clip_keeps_the_next_fill_inside_the_path`, `put_image_data_replaces_the_pixels_and_create_image_data_is_blank`, `draw_image_three_arguments_use_the_source_size`, `draw_image_nine_arguments_crop_the_source`). Limits: `fillText`/`strokeText` and `measureText` report nothing (the host shapes text), gradients/patterns and `toDataURL` are absent, `lineCap`/`lineJoin`/dashes are accepted but not painted, and a side above 4096 px is clamped |
| WebGL | 3D, GPU charts | ❌ |
| `IntersectionObserver` / `ResizeObserver` | lazy-load, responsive | ✅ real geometry from the frame the host painted (`WebContext::set_layout_snapshot`, published by `InteractivePage` after each render and scroll), entries only on change, unchanged frames skipped (39–45 ns per idle flush, 42 ns on the last run; measure: `swiftforge-bench/tests/google.rs`). Limits: viewport root, px `rootMargin`, main document only (see `js.md`) |

## Documented gaps (required by some frameworks, not yet implemented)

| Gap | Blocks |
|---|---|
| `contenteditable`, `selectionStart`/`setSelectionRange` | editors (CodeMirror, TipTap), any text editing |
| WebGL (Canvas 2D exists, with the limits in the table above) | 3D libraries, GPU-driven chart engines |
| `Intl` locale data and time zones (only `en`/`fr` tables; dates always UTC) | localized dates/numbers, some UI libraries |
| Tracing/generational GC (only a cycle collector exists) | long-running pages, tab stability |
| CSS transitions | animated UI (`z-index`/stacking works; see `css.md`) |
| `object-fit`, `filter`, `backdrop-filter` | image/video layouts, modern design systems |

## Per-framework notes

- **React 19 / TanStack Start**: the real Croissant app renders; the remaining
  known issue is the client-side `/` → `/en` redirect re-render using stale
  matches (`STREAMING_HYDRATION_STATUS.md`).
- **Preact / React-Redux**: bundles still hit parser/DOM gaps (documented by the
  Speedometer runner per suite).
- **Vue**: Options API patterns work; Composition API reactivity has real
  `Proxy` traps now (no `Proxy.revocable`, no `defineProperty`/prototype traps).
- **Svelte / Lit**: template + DOM building works; custom elements and shadow
  DOM are implemented, so Lit suites are no longer blocked on the DOM layer.
- **jQuery**: bundles load against a minimal stub; a full selector engine and
  the jQuery API surface are not provided.
- **Web Components**: TodoMVC-WebComponents does not complete yet — its items
  live in shadow roots and the suite's own lookup answers empty.

## Reproducing

```sh
cargo test -p swiftforge-test-support --test compat -- --nocapture
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture   # needs /tmp/speedo
```

The probe test prints `[PASS]/[FAIL]` per capability and fails if any regress.
The Speedometer tests skip with a notice when the official mirror is absent.
Compatibility claims are limited to what these tests verify; gaps are explicit.
