# Accessibility foundations (M10)

Full accessibility is a non-goal for early releases, but the engine is designed
so it can be added without rearchitecting. This page records what is exposed
today, with the test that proves it, and what is still missing.

## The accessibility tree

`swiftforge-a11y` builds a tree of nodes from the live document and its layout
geometry: role, name, value, states, live-region politeness, and a frame in
document coordinates. It takes the document, the viewport size and the CSP
inline-style flag through its `PageSource` trait; `swiftforge-page/src/a11y.rs`
implements that trait for the page and re-exports the types, so the engine path
is unchanged. The tests stay in `swiftforge-page/tests/a11y.rs`.

| Capability | State | Test |
| --- | --- | --- |
| Role, name and frame from layout | ✅ | `a11y.rs::a_button_exposes_its_role_its_name_and_its_frame` |
| A `display: none` box is not exposed | ✅ | same test (only one button is exposed) |
| Live region change is announced | ✅ | `a11y.rs::a_live_region_announces_its_change` |
| Role from tag (`button`, `a[href]`, `h1`–`h6`, `input`, `img`, …) | ✅ | same tests |
| Role from an explicit `role=` attribute | ✅ | `a11y.rs::a_button_exposes_its_role_its_name_and_its_frame` |
| Name from `aria-labelledby`, `aria-label`, text, `alt`, `<label>` | ✅ | same tests |
| States: `aria-checked`, `aria-expanded`, `aria-pressed`, `aria-selected`, `disabled`, `required` | ✅ (parsed) | no test yet: the tree exposes them, nothing asserts them |
| `aria-live="polite"` / `assertive`, `role=status` / `alert` | ✅ | `a11y.rs::a_live_region_announces_its_change` |

The tree is rebuilt from the document on request, so a script change is visible
without a second copy of the page state. Style and layout are recomputed for it
(the cost is one layout pass).

### Limits of the tree

- An inline element folded into a paragraph (`<a>` inside `<p>`) has no layout
  box of its own, so it exposes its nearest laid-out ancestor's frame and sets
  `exact_frame` to `false`. A host must not report that frame as the link's own.
- A role or tag the engine does not know is exposed as `Generic`; nothing is
  guessed from a class name.
- Coverage is not claimed for the full ARIA name and description algorithm, nor
  for `aria-describedby`, `aria-owns` or `aria-activedescendant`.
- The state fields are parsed but no test asserts them yet.

## Not exposed to VoiceOver yet

The tree has no `sf_*` call, so the shell cannot read it and VoiceOver is told
nothing. Stream `07-device` holds `swiftforge-ffi` this round; the call this
needs is `sf_page_accessibility_json(handle) -> *const c_char` (the tree as
JSON, node handles included), plus a Swift wrapper that builds the
`NSAccessibility` elements. The Swift test named by the plan
(`AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`) is not
written: a test of a Swift model fed by a hand-written JSON string would pass
without proving that the engine reaches VoiceOver.

Keyboard focus is the element the last click focused, or the one Tab / Shift-Tab
reached (`swiftforge-page/tests/focus_rules.rs`, `keyboard.rs`). Tab walks the
document's focusable elements in order, skips a disabled or `tabindex="-1"` one
and wraps at the ends; Shift-Tab walks back, and the engine paints its ring around
the element a Tab reached (`swiftforge-page/tests/focus_order.rs::tab_moves_focus_to_the_next_focusable_element`).
The ring is the engine's own, not a UA `:focus-visible` rule, and it is painted
only for a keyboard move. A box that already paints an authored `outline` (a
`:focus` rule, for example) keeps that ring and gets no second one
(`swiftforge-page/tests/focus_order.rs::the_engine_ring_does_not_double_an_authored_outline`).
`aria-activedescendant` is still not followed.

## Also not built in this stream

- **Find in page:** needs exact match geometry, which needs the layout text
  metrics in `swiftforge-page` (today `swiftforge-text` is only a dev
  dependency) and a page-side state to hold the current match.
- **Downloads:** no store and no download list; nothing starts a download.
- **Print to PDF:** no PDF writer.
- **Extensions:** no `swiftforge-webapi` extension surface, so no content script
  and no `a_content_script_sees_only_the_document_it_declares` test.
- **History:** the engine keeps back/forward entries; the shell has no visit
  history list.
- **Sync:** a later decision; nothing is stored off the machine.

These are documented so nothing is silently claimed as accessible.
