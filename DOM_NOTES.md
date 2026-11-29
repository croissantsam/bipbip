# DOM + Event-Loop Fixes for Frameworks

## Summary

This project implements the DOM/Web API layer for the SwiftForge browser engine. The current state is:

### WebAPI Tests
- `cargo test -p swiftforge-webapi` passes with 13 frame abstraction tests and 6 webapi tests.

### Speedometer 3.1 Status
- `TodoMVC-Lit-Complex-DOM`: FAIL - `TypeError: undefined is not a function` at `querySelector`
  - The benchmark calls `document.querySelector(...)` which returns `undefined`
  - This is the primary DOM gap blocking this suite
  
- Other suites (TodoMVC-jQuery, TodoMVC-Backbone): FAIL with `jQuery is not defined` + event-loop budget exhausted
  - These are related to missing jQuery global and event-loop budget issues

- Event-loop budget exhausted: Several suites hit the 20000 pump budget limit
  - Related to timers/rAF/microtasks not settling properly

### Known Gaps (from TASK.md)
1. **querySelector/querySelectorAll**: `document.querySelector` returns `undefined`
   - The function is implemented in `DOMHandle::call` but not accessible as a property
   - Property access goes through `WebContext::get_prop` → `DOMHandle::get`, which doesn't have `querySelector`

2. **jQuery/Backbone support**: `jQuery is not defined`
   - Missing jQuery global object

3. **Event-loop budget**: `event-loop budget exhausted (20000 pumps)`
   - Timer/rAF/microtask ordering issues
   - `setTimeout(0)`/rAF loops don't terminate via the deadline

4. **getElementById, classList, style, focus/blur/click, getBoundingClientRect, replaceChildren, insertBefore, removeChild, createDocumentFragment, cloneNode, children/childNodes, firstChild/lastChild, nextSibling/previousSibling, parentElement, event model (bubbling/capture), DOMContentLoaded/load reliability**

### Progress
- WebAPI test suite: ALL PASSES (19 tests)
- WebAPI `cargo test -p swiftforge-webapi`: PASSES
- Speedometer suites: Partially blocked by DOM/API gaps

### Next Steps
- Fix `querySelector`/`querySelectorAll` property access on document
- Add jQuery global support
- Fix event-loop budget/pump issues
- Fix timer/rAF/microtask ordering
