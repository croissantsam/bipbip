# 0076 — A host contract for native functions

Status: accepted (2026-12-11). Implemented: `NativeFn` takes `&mut dyn
NativeHost`, the interpreter implements the contract, and `Microtask` takes the
same host, so no native callback names `Interpreter`. Not done: `Env`/`Scope`
and the bytecode `Chunk` still tie `value.rs` to `runtime`, so the value crate
and the `runtime/builtins` / `runtime/generator` moves come after that.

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

The type is not the only edge. `value.rs` also names `crate::runtime::Env` (in
`Function::User` and `Function::Bytecode`) and `crate::runtime::bytecode::Chunk`
(in `Function::Bytecode`), and `Microtask` is
`Box<dyn FnOnce(&mut Interpreter) -> Result<()>>`. The value model cannot move
to its own crate while those names point back at the interpreter.

## Decision

**One contract, measured from its callers.** `runtime/native.rs` declares
`NativeHost` with the operations the built-ins, the member methods and the
generator already call on their interpreter argument: calls and construction,
member read/write/delete, own keys, the conversions, the promise set, the
`eval` entry points, the error value and the diagnostic stack. The list is 37
methods and three accessors (`global`, `ctx`, `current_module`), read from the
call sites rather than designed from the outside. `Interpreter` implements it by
forwarding, and a unit test calls `get_member` and `new_promise` through the
trait and reads the global scope, so the seam is exercised.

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
3. **Move `Env`/`Scope` into the value graph**, then `Chunk`, so `value.rs`
   names no `runtime` type.
4. **Move the value model and the contract to their own crate**, then
   `runtime/builtins` and `runtime/generator` behind it.

The dependent crates that build native functions adapt at the annotation only
(`swiftforge-webaudio`, `swiftforge-webcodecs`, `swiftforge-canvas`,
`swiftforge-cache-storage`, and `examples/test262_run.rs`): they annotate
`&mut dyn swiftforge_js::runtime::native::NativeHost` instead of
`&mut Interpreter`.

## Consequences

- Behaviour is unchanged: a native function runs the same code; only the
  parameter type, the field reads and the helper signatures changed. No test
  assertion changed.
- `swiftforge-js` is **26 344** lines (`src/` 19 736 + `tests/` 6 608), 6 344
  over rule 8. The contract and the flip add 267 lines while the crate is over
  the limit — a deliberate exception the user asked for, named here: the seam
  has to exist before the family moves, and those remove far more than this.
  No other crate grew.
- The contract names `Value`, `Object`, `Promise`, `Env`, `Expr`, `BinaryOp`
  and `Context`. It is `pub(crate)` for now; when step 4 moves it beside
  `NativeFn`, it becomes public and the interpreter implements it from outside.
- `enqueue` and the bytecode tier are deliberately absent. Listing them now
  would only move the interpreter reference into a signature.
- Tests: the crate's suite passes as before, and
  `runtime::native::tests::the_host_contract_forwards_to_the_interpreter`
  covers the forwarding.

## Alternatives

- **Make the interpreter generic over the host.** Every `Value`, `Function` and
  `Object` would take the parameter, and every call site with them.
- **Keep `NativeFn` and move the built-ins with a copy of `Value`.** Two value
  models cannot share an object identity or a prototype chain.
- **Move `runtime/generator` first.** Its resumptions are `NativeFn`s too, so it
  hits the same cycle.
