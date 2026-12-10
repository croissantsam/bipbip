# 0046 — One backend per page, chosen once

Status: accepted (2026-12-10).

## Context

`SFPage` held the document twice: `page: Option<InteractivePage>` for the
in-process engine and `remote: Option<RemotePage>` for the renderer process.
Production only ever fills `remote`; a debug/test shell that sets
`SF_RENDERER=in-process` only ever fills `page` (ADR 0010, ADR 0041).

Every `sf_*` function therefore opened with the same fork:

```rust
if let Some(renderer) = &mut page.remote {
    …return renderer.something();
}
if let Some(ip) = &mut page.page {
    …something else
}
```

`ffi/src/page.rs` alone had 16 `page.remote` accesses and 13 `page.page` ones;
the crate had 47 mentions of `remote`. Each operation had two bodies. A fix
made to one side could miss the other, and the compiler could not see it: the
two chains call different methods with the same intent, so nothing links them.
The permission pump had the same shape, and so did the load, inspect and
navigation paths.

## Decision

**`SFPage` holds one value: `backend: Option<Backend>`.** `Backend` is a
crate-private enum in `swiftforge-ffi/src/backend.rs`:

```rust
pub(crate) enum Backend {
    Remote(RemotePage),
    Local(Box<InteractivePage>),
}
```

`Backend` carries one method per operation the ABI offers (`width`, `pixels`,
`eval`, `click`, `pointer`, `key`, `resize`, `load_url`, `text_runs_json`,
`accessibility_json`, `take_permissions`, `answer_permission`, …). Each method
is one `match` with one arm per side, and it is the only place that knows the
difference. `sf_*` functions call the method once; they no longer name a
backend, and they no longer hold two copies of a body.

Where a side has nothing to answer — a local page has no renderer pid, no crash
reason, no child frames — the method returns the neutral value (0, `None`,
`false`) with a comment saying why, instead of a call site guessing.

Two places keep a real branch, because the difference is in kind, not shape:

- `sf_page_set_permission_handler`: a renderer page stores a callback for
  prompts that arrive as messages; a local page installs a `PermissionHost` on
  the engine that asks in-process.
- `sf_page_set_frame_isolation`: answers `SF_ERR_UNIMPLEMENTED` locally, which
  the backend reports as `false`.

## Consequences

- One body per operation. A change to what `sf_page_click` does is made once.
- `sf_page_is_remote` still reports which side is running, and every observable
  answer is unchanged: the same status codes, the same error messages, the same
  repaint rules (a local click and key repaint only when the DOM signature
  changed), and the same permission pump after eval, dispatch, key and render.
- A test shell's page starts with no backend; the first load creates the local
  one at the same 1280×800 default the engine used before, so a load keeps its
  old behaviour and `node_count` still answers 0 before a document exists.
- `backend.rs` is 459 lines; `page.rs` dropped 104, `lib.rs` 44 and
  `navigation.rs` 55. The crate is 2 858 lines against 2 621 before: the enum
  states every operation once, in one place, which costs a little more text than
  the two copies it replaced but has one behaviour per operation.
- A new ABI call now adds one method to `Backend`, not two branches to a
  function.
- The 30 `swiftforge-ffi` tests and the 14 renderer-process tests in
  `swiftforge-renderer/tests/ffi_remote.rs` pass unchanged, so both sides are
  proven.
