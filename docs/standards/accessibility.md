# Accessibility foundations (M10)

Full accessibility is a non-goal for early releases, but the engine is designed
so it can be added without rearchitecting.

## Foundations in place

- **Stable node handles**: the DOM uses `NodeId` handles, so an accessibility
  tree can reference nodes by id and stay valid across mutations.
- **Node kinds**: elements/text/comments are tagged, enabling role/name/geometry
  extraction later.
- **Layout geometry**: every layout box has absolute geometry, which an a11y
  tree needs for hit-testing and ordering.
- **Event model**: DOM events + bubbling exist, so accessible actions (click via
  keyboard) can be routed through the same handlers.

## Planned (future)

- Build an accessibility tree from layout + semantics (roles, names, states).
- Map macOS VoiceOver / NSAccessibility to the engine tree via the FFI.
- Keyboard focus management and a focus ring in the display list.
- ARIA attribute parsing and name computation.

## Explicit gaps

- No accessibility tree yet.
- No keyboard focus system yet (input is pointer-first).
- No ARIA support yet.

These are documented so nothing is silently claimed as accessible.