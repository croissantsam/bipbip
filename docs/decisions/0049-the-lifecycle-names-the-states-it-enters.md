# 0049 — The lifecycle names the states the engine enters

Status: accepted (2026-12-10).

## Context

`PageState` in `swiftforge-core` declared ten states:

```
Created, Navigating, ReceivingResponse, Parsing, DomReady, StylesLayout,
LoadComplete, Interactive, Suspended, Closed
```

The engine entered three of them. `Page::new` set `Created`, `navigate` moved to
`Navigating`, and `navigate` then moved to `Closed` and returned
`Error::Unimplemented("navigation")` — the M0 stub. No code ever set the other
seven. They travelled as public enum variants, as seven arms of `as_str`, as
seven arms of `state_cstr` in `swiftforge-ffi`, and as seven cases of
`SFPageState` in the Swift shell.

The result read as capability. A reader of `PageState` saw a pipeline that
reports parsing, DOM readiness and layout completion; the engine has none of
that through this type. The trace log had the same defect: seven names that
could never appear in it.

## Decision

**`PageState` has three variants: `Created`, `Navigating`, `Closed`.** Each one
has a setter in the code today:

- `Created` — `Page::new`.
- `Navigating` — the start of `Page::navigate`, the "a load was asked for" event.
- `Closed` — the end of `Page::navigate`, which is where the stub stops.

The string labels (`"created"`, `"navigating"`, `"closed"`) are unchanged: they
are the ABI's stable values. `state_cstr` in `swiftforge-ffi` and `SFPageState`
in the shell follow the enum, so the three layers name the same three states.

The next state is added in the change that enters it, with its trace event and a
test that reads it back through `sf_page_state`. A state with no setter is not a
placeholder to keep; it is a claim the engine cannot support.

## Consequences

- The observable answers are unchanged. `sf_page_state` answers `"created"`
  before the first load and `"closed"` after `navigate`, and `navigate` still
  raises the two trace events `created → navigating` and `navigating → closed`
  and still returns `SF_ERR_UNIMPLEMENTED`.
- The public API of `swiftforge-core` loses seven variants. No crate in the
  workspace matched on them; the shell's `SFPageState` had no `switch` over it,
  only `rawValue` in the status line.
- A lifecycle state now costs one enum arm, one `as_str` arm, one `state_cstr`
  arm and one Swift case — all in the same change — so the four places cannot
  drift apart unnoticed again.
- `swiftforge-core/tests/lifecycle.rs` passes unchanged: it asserts
  `Created` on a new page and `Closed` after `navigate`.
- `Page::transition` stays: it is the one place that writes a state and emits
  the trace event, so a stage added later does not write `self.state` directly.
