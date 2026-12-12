//! Bytecode tier (ADR 0042 step 2): a compiler and a stack VM for the pure
//! computational subset of JavaScript.
//!
//! Why: the tree walker re-walks the AST on every evaluation, so a loop pays a
//! `match` on the node kind per statement and per operator. A bytecode form
//! turns that walk into a linear instruction stream with jumps. The tree walker
//! stays the oracle; the two must answer the same value for the same program.
//!
//! Since ADR 0050 step 1, `Interpreter::run_program` takes this path for every
//! program `compile` accepts and the tree walker for the rest. The executor runs
//! one loop over explicit `Frame`s (chunk, instruction pointer, slot base) on a
//! shared slot stack, so a compiled callee can later push a frame instead of
//! re-entering the walker.
//!
//! Two rules keep the tier honest and small:
//!
//! - **Compilation is all-or-nothing per program.** One construct outside the
//!   subset makes [`compile`] answer `None`, and the whole program stays on the
//!   tree walker. A program is never half-run by one engine and half by the
//!   other, so there is no second semantics to keep in step, and a `Some`
//!   answer proves the tier can run that program.
//! - **Shared semantics, not copies.** Operators, name lookup and the error
//!   text go through the walker's own helpers (`Interpreter::add_values`,
//!   `binary_values`, `eval_ident`, `to_number_primitive`), so the two engines
//!   cannot drift; only what no helper covers is written here.
//!
//! The subset: number/string/boolean/null/undefined literals, identifiers
//! (a compiler slot, or the same global lookup `eval_ident` does), unary
//! operators except `delete`, binary operators except `in`/`instanceof`,
//! `&&`/`||`/`??`, the conditional and comma operators, `=` (on a binding or a
//! member) and the arithmetic compound assignments on a binding, `var`/`let`/
//! `const` declarations, `if`/`else`, `while`, `do-while`, `for` (the parser
//! desugars it), blocks, unlabeled `break`/`continue`, member reads (`a.b`,
//! `a[k]`), calls (`f(x)`, `a.b(x)`) and a top-level function declaration.
//!
//! A function declaration, and an anonymous function or arrow expression,
//! compiles into a chunk of its own (`MakeFunction`). Calling one **pushes a
//! frame** in this loop: the parameters take the leading slots, `return` pops
//! the frame and leaves its value on the caller's operand stack. A call to
//! anything else (a native builtin, a tree-walked function) goes through
//! `Interpreter::call` as before, and a method call goes through the same three
//! steps the walker's call arm takes in that order: the host's own method
//! (`Context::call_method`), then the member lookup, then the call with the
//! receiver as `this`.
//!
//! **Environment.** A program that declares a function keeps its top-level
//! bindings in the global environment instead of frame slots: a compiled body
//! closed over that environment, and reads its free names through it. A body
//! that builds a nested function stays on the walker, because the inner
//! function would capture a frame whose locals are slots it cannot see; the
//! same applies to a named function expression (which binds its own name),
//! `arguments`, and an arrow that reads `this`. That global mode is only used
//! when every block-scoped declaration of the program sits at the top level: a
//! `let`/`const` inside a block needs a scope of its own, which slots can hold
//! and one global environment cannot, so such a program stays on the walker
//! rather than run with different shadowing.
//!
//! Everything else — an object or array literal, `new`, `delete`, `in`,
//! `instanceof`, `++`/`--`, the logical assignments, `try`, `switch`, a label,
//! `for..in`/`for..of`, `with`, a module, a generator, `await`/`yield`, a
//! function declaration below the top level, and a method call named
//! `dispatchEvent`, `click` or `attachShadow` (the walker special-cases those on
//! a host node before any member lookup) — keeps the program on the tree walker.
//! See `docs/standards/js.md` for the row this fills.
//!
//! Limits, stated because they matter: in slot mode locals live in one frame per
//! program, so two iterations of a loop share a slot — which is why that mode
//! has no closures. The frame is a flat `Vec<Value>`, not a traced root set, so
//! ADR 0042 step 2 is only partially done; a value in a slot is an ordinary
//! reference-counted value.

use crate::ast;

/// The instruction set and the compiled program, defined beside the value
/// model (ADR 0076 step 3) and re-exported here so the tier's own paths, and
/// `crate::runtime::bytecode::Chunk` at the crate root, keep resolving.
pub use crate::chunk::{Chunk, Instr};

mod compiler;
mod scan;
mod vm;

/// Compile `program`, or answer `None` when one of its nodes is outside the
/// subset. The answer is all-or-nothing on purpose (see the module docs).
///
/// The chunk is shared by reference: compilation and execution hold the same
/// allocation, and a run copies no instructions. A function body's chunk is
/// shared the same way, because `Chunk::functions` holds `Rc`s.
pub fn compile(program: &ast::Program) -> Option<std::rc::Rc<Chunk>> {
    compiler::compile(program)
}
