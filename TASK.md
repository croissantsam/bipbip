# Task: Fix DOM/Web API gaps blocking Speedometer suites

You are working in the SwiftForge browser engine (Rust). Your job is the
DOM / Web API layer in crate `swiftforge-webapi`. Edit ONLY:
- `rust/crates/swiftforge-webapi/src/dom.rs`
- `rust/crates/swiftforge-webapi/src/context.rs`
- `rust/crates/swiftforge-webapi/src/event.rs`
- `rust/crates/swiftforge-webapi/src/timers.rs`
- `rust/crates/swiftforge-webapi/src/eventloop.rs`

Do NOT edit the swiftforge-js crate or other crates. Other agents own those.

## Goal
Real Speedometer 3.1 suites fail because of missing/incorrect DOM APIs and
event-loop behavior. Implement them generally (never special-case Speedometer).

## Known failing areas (use SF_SPEEDO_ONLY to reproduce)
`SF_SPEEDO_ONLY=TodoMVC-Lit-Complex-DOM cargo test -p swiftforge-bench --test speedometer_full -- --nocapture`

- TodoMVC-Lit-Complex-DOM: `querySelector ... TypeError: undefined is not a
  function` (querySelector on a shadow root / element returns something wrong).
- TodoMVC-jQuery: `jQuery is not defined` + `event-loop budget exhausted`.
- TodoMVC-Backbone: `jQuery is not defined` + event-loop budget exhausted.
- Several suites: `event-loop budget exhausted (20000 pumps)` — timers/rAF/
  microtasks not settling; investigate the pump loop and timer/rAF scheduling.

## Likely gaps to implement/fix
- `querySelector`/`querySelectorAll` correctness (return real nodes/NodeList,
  support on Element and ShadowRoot), `getElementById`, `matches`/`closest`.
- `classList` (add/remove/toggle/contains), `dataset`, `style.setProperty/
  getPropertyValue/removeProperty`, `getAttribute/setAttribute/removeAttribute`.
- `focus`/`blur`/`click` dispatch, `getBoundingClientRect` real geometry,
  `replaceChildren`, `insertBefore`/`removeChild`/`append`/`prepend`,
  `createDocumentFragment`, `cloneNode`, `children`/`childNodes`/`firstChild`/
  `lastChild`/`nextSibling`/`previousSibling`/`parentElement`.
- Event model: bubbling/capture, `event.target/currentTarget`, `CustomEvent`
  detail, `DOMContentLoaded`/`load` reliability, `Event` constructor.
- Timers/rAF/microtask ordering so the event loop settles instead of exhausting
  the pump budget (a busy `setTimeout(0)`/rAF loop must still terminate via the
  deadline, but genuine app init must complete).

## Method
- Reproduce, read the error, implement the missing behavior, add/adjust tests in
  `swiftforge-webapi`, re-run until the suite advances or the blocker clearly
  moves to the parser/runtime area (note it in the summary).

## Done criteria
- `cargo test -p swiftforge-webapi` passes.
- Targeted suites advance past the DOM/event-loop errors above.
- Commit: `git add -A && git commit -m "webapi: DOM + event-loop fixes for frameworks"`.
- Write `DOM_NOTES.md` summarizing fixes and which suites advanced.

Work autonomously. Run commands. Do not ask questions.