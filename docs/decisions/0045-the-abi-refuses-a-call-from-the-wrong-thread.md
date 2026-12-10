# 0045 — The C ABI refuses a call from the wrong thread

Status: accepted (2026-12-10).

## Context

Since M1 the engine has been thread-confined: every FFI call must run on the
thread that created the engine. That rule lived in a doc comment and in
`docs/architecture/overview.md`, and in nothing else.

The rule is not a style preference. `SFPage` holds an `InteractivePage`
(`Rc`, `RefCell`, a tree-walking interpreter) and a `RemotePage` (a pipe to a
renderer process with a reader thread). Neither is `Send`. A call from another
thread races the reader thread's writes and the `RefCell` borrows; the result
is undefined behaviour with no diagnostic, no error and no crash page. The
shell happens to funnel every call onto one serial thread (ADR 0041), so the
bug was one `DispatchQueue` away from being real.

## Decision

**Every `sf_*` call that receives an engine or a page checks the calling thread
first, and refuses a mismatch with status code 7.**

- `SFEngine` and `SFPage` carry `owner: ThreadId`, set in `sf_engine_create`
  and copied by `sf_page_create`.
- `on_owner_thread` is one `ThreadId` comparison, no allocation, no new
  dependency. `wrong_thread` records a message in the existing thread-local
  error buffer and returns `SF_ERR_WRONG_THREAD = 7`.
- A refused call changes nothing. A scalar getter answers `0`/`0.0`/`null`/
  `false`; a status call answers 7; `sf_page_destroy` and
  `sf_engine_destroy` free nothing. A handle reached from the wrong thread
  therefore **leaks** instead of being dropped off its own thread: a leak is a
  reported misuse, a double free is memory corruption.
- `sf_engine_last_error` and `sf_string_free` stay unconditional. The first
  reads this thread's own buffer; the second frees a `CString` it was handed,
  which is safe from any thread. `sf_engine_create` binds the owner, so it has
  nothing to compare against yet.
- The Swift shell mirrors the codes it can receive:
  `macos/Shell/EngineBridge.swift` now names 5, 6 and 7 instead of folding
  them into `.internalError`.

The check runs in every build, not only a debug build: a wrong-thread call is
a programming error the same way a null handle is, and the reason to catch it
is that the alternative is silent memory corruption.

## Consequences

- A misused handle reports `wrong thread` through `sf_engine_last_error` and
  through the status code, instead of corrupting the renderer pipe.
- Two tests pin it (`rust/crates/swiftforge-ffi/tests/threads.rs`):
  `a_call_from_another_thread_is_refused_and_changes_nothing` and
  `a_getter_on_the_wrong_thread_answers_empty_and_frees_nothing`.
- Cost is one `ThreadId` compare per call; `sf_page_copy_pixels` and the
  scroll path are the hottest callers, and both are dominated by the copy or
  the repaint.
- The precondition is unchanged for a correct caller. The shell still runs
  every call on `swiftforge.engine` (ADR 0041), so nothing in the app changes.
- The guard is a runtime check, not a type-level one. Making `SFPage` `!Send`
  at the ABI would need a wrapper the C header cannot express; the next step,
  if the check ever fires in practice, is a thread-local engine registry so
  that a handle passed to the wrong thread cannot even be dereferenced.
