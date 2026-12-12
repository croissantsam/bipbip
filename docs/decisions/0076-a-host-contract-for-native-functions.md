# 0076 — A host contract for native functions

Status: accepted (2026-12-11). Implemented: `NativeFn` takes `&mut dyn
NativeHost`, the interpreter implements the contract, `Microtask` takes the same
host, `Env`/`Scope` live in `src/env.rs`, `Chunk` in `src/chunk.rs` and the
contract in `src/host.rs`, beside the value model. `value.rs` names no
`runtime` type. The contract also no longer names `Context`: it asks
`module_source` and `page_identity` instead, so a crate can hold it without the
interpreter's `Context` trait.

**Not done: the value crate.** An attempt to create it found that the value
model's inherent methods (`as_object`, the string conversions, the member
helpers) live across `runtime`, not in `value.rs`; moving `Value` first gives
264 compile errors because those `impl Value` blocks become illegal outside
the defining crate. The move must wait for a step that collects them into the
value model; the attempt was reverted, and the tree is the state above.

## Context

ADR 0075 left `swiftforge-js` at 26 077 lines, 6 077 over rule 8. The two
families that pay the rest are `runtime/builtins` (4 146) and
`runtime/generator` (2 376). Neither can leave today:

```rust
pub type NativeFn =
    Box<dyn Fn(&mut crate::runtime::Interpreter, Value, Vec<Value>) -> Result<Value>>;
```

Every built-in and every generator resumption is a `Function::Native`, so a
moved crate would have to name `Interpreter` and depend on `swiftforge-js`
while `swiftforge-js` installs it — a cycle.

The type is not the only edge. `value.rs` also named `crate::runtime::Env` (in
`Function::User` and `Function::Bytecode`), `crate::runtime::bytecode::Chunk`
(in `Function::Bytecode`), and `Microtask` was
`Box<dyn FnOnce(&mut Interpreter) -> Result<()>>`. The value model cannot move
to its own crate while those names point back at the interpreter. `Env`,
`Scope`, `Chunk` and the contract are out (step 3); `value.rs` only calls
`runtime::{gc,bigint}` functions now.

## Decision

**One contract, measured from its callers.** `runtime/native.rs` declares
`NativeHost` with the operations the built-ins, the member methods and the
generator already call on their interpreter argument: calls and construction,
member read/write/delete, own keys, the conversions, the promise set, the
`eval` entry points, the error value and the diagnostic stack. The list is 39
calls plus two field get/set pairs, read from the call sites rather than
designed from the outside. `Interpreter` implements it by forwarding: one macro
list holds the names, and its `@field` arm writes the `Copy` getter and setter
pair, so no forwarder is hand-written. A unit test calls `get_member` and
`new_promise` through the trait and reads the global scope, so the seam is
exercised.

**The ordered steps that follow**, each own change:

1. **Done.** `NativeFn` is `Box<dyn Fn(&mut dyn NativeHost, Value, Vec<Value>)
   -> Result<Value>>`. Closure bodies that only call methods kept compiling;
   the ones that read `global`, `ctx` or `current_module` take the accessor;
   helpers typed `&mut Interpreter` widened to `&mut dyn NativeHost`
   (`member/string.rs`, `member/array_methods.rs`, `builtins/object.rs`,
   `builtins/collections.rs`, `clone.rs`, `bigint::boxed`, `shared_memory.rs`).
   The generator keeps its work in `swiftforge-js` and exposes two entry points
   on the contract, `resume_generator` and `drive_generator`.
2. **Done.** `Microtask` is `Box<dyn FnOnce(&mut dyn NativeHost) -> Result<()>>`,
   so the queue no longer names the interpreter either.
3. **Done.** `Env`/`Scope` moved to `src/env.rs` (`runtime.rs` re-exports them
   with `enclosing_var_scope`, so every path keeps resolving; scope creation
   still goes through `runtime::gc`, and the collector reads the fields, so
   they are `pub(crate)`). `Chunk` and its `Instr` set moved to `src/chunk.rs`,
   re-exported by `runtime::bytecode`. The contract itself moved to
   `src/host.rs`, beside `NativeFn`, with `runtime::native` keeping the old
   path; `global`, `current_module` and `native_construct` are `pub(crate)` so
   the forwarding impl still reads them. `value.rs` names no `runtime` type.
4. **Move the value model and the contract to their own crate**, then
   `runtime/builtins` and `runtime/generator` behind it. Prerequisite found by
   the first attempt: the inherent `impl Value` / `impl Function` blocks spread
   over `runtime` (`objects.rs`, `strings.rs`, `member/*`, `proto.rs`) must
   collect into the value model first, or 264 uses fail the moment `Value`
   leaves the crate.

The dependent crates that build native functions adapt at the annotation only
(`swiftforge-webaudio`, `swiftforge-webcodecs`, `swiftforge-canvas`,
`swiftforge-cache-storage`, and `examples/test262_run.rs`): they annotate
`&mut dyn swiftforge_js::runtime::native::NativeHost` instead of
`&mut Interpreter`.

## Consequences

- Behaviour is unchanged: a native function runs the same code; only the
  parameter type, the field reads and the helper signatures changed. No test
  assertion changed.
- `swiftforge-js` is **26 379** lines (`src/` 19 771 + `tests/` 6 608), 6 379
  over rule 8. The contract, the flip and the three moves add 138 lines while
  the crate is over the limit — a deliberate exception the user asked for,
  named here: the seam has to exist before the family moves, and those remove
  far more than this. No other crate grew. `src/env.rs` is 131 lines,
  `src/chunk.rs` 115, `src/host.rs` 212 and `runtime/native.rs` 6 (a
  re-export); `runtime.rs` and `runtime/bytecode/mod.rs` shrank by 118 and 126.
- The contract names `Value`, `Object`, `Promise`, `Env`, `Expr`, `BinaryOp`
  and `Error`, and it now sits beside `NativeFn`. It is public at
  `swiftforge_js::host::NativeHost`, at the crate root, and through the old
  `swiftforge_js::runtime::native::NativeHost` path, because a crate outside
  `swiftforge-js` must annotate its closure with it. When step 4 moves it to
  the value crate, the interpreter implements it from outside.
- The bytecode tier is deliberately absent. Listing it now would only move the
  interpreter reference into a signature.
- Tests: the crate's suite passes as before, and
  `runtime::native::tests::a_native_function_reaches_the_interpreter_through_the_contract`
  covers the forwarding.

## Alternatives

- **Make the interpreter generic over the host.** Every `Value`, `Function` and
  `Object` would take the parameter, and every call site with them.
- **Keep `NativeFn` and move the built-ins with a copy of `Value`.** Two value
  models cannot share an object identity or a prototype chain.
- **Move `runtime/generator` first.** Its resumptions are `NativeFn`s too, so it
  hits the same cycle.
