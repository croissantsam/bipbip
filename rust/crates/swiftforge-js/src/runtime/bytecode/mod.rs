//! Bytecode tier (ADR 0042 step 2): a compiler and a stack VM for the pure
//! computational subset of JavaScript.
//!
//! Why: the tree walker re-walks the AST on every evaluation, so a loop pays a
//! `match` on the node kind per statement and per operator. A bytecode form
//! turns that walk into a linear instruction stream with jumps. The tree walker
//! stays the oracle; the two must answer the same value for the same program.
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
//! A call is not a second evaluator: the callee runs on the tree walker. A
//! top-level `function f(){}` is instantiated by the walker's own hoist into the
//! global scope — the same object, with the same identity, that a tree-walked
//! program would see — and the chunk reaches it through the ordinary global
//! lookup. A method call goes through the same three steps the walker's call arm
//! takes in that order: the host's own method (`Context::call_method`), then the
//! member lookup, then `call_with_this` with the receiver as `this`.
//!
//! Everything else — an object, array or function literal, `new`, `delete`,
//! `in`, `instanceof`, `++`/`--`, the logical assignments, `try`, `switch`, a
//! label, `for..in`/`for..of`, `with`, a module, a generator, `await`/`yield`,
//! a function declaration below the top level, and a method call named
//! `dispatchEvent`, `click` or `attachShadow` (the walker special-cases those on
//! a host node before any member lookup) — keeps the program on the tree
//! walker. See `docs/standards/js.md` for the row this fills.
//!
//! Limits, stated because they matter: locals live in one frame of slots per
//! program, so two iterations of a loop share a slot, and a closure created
//! *inside* the program would capture that one frame rather than one per call —
//! which is why a function literal is still outside the subset. The frame is a
//! flat `Vec<Value>`, not a traced root set, so ADR 0042 step 2 is only partially
//! done; a value in a slot is an ordinary reference-counted value.

use crate::ast;
use crate::value::Value;

mod compiler;
mod vm;

/// One instruction. Operands are indices into the chunk's tables or a target
/// instruction offset.
#[derive(Debug, Clone, Copy)]
pub enum Instr {
    /// Push `constants[i]`.
    Const(u32),
    /// Push `undefined` (a declaration with no initializer).
    Undefined,
    /// Push `frame[slot]`.
    LoadSlot(u16),
    /// Pop the value and write it to `frame[slot]`.
    StoreSlot(u16),
    /// Push the binding `names[i]`, looked up through `eval_ident` — so the
    /// error text and the offset match the tree walker exactly.
    LoadGlobal { name: u32, offset: u32 },
    /// Pop the value and assign it to the binding `names[i]`, defining a global
    /// binding when it does not exist yet (sloppy mode, as the walker does).
    StoreGlobal { name: u32, offset: u32 },
    /// Duplicate the top of the stack (an assignment leaves its value behind).
    Dup,
    /// Exchange the top two values. A compound assignment evaluates its
    /// right-hand side first, as the walker does, so the target has to move
    /// below it before the operator runs.
    Swap,
    Pop,
    Unary(ast::UnaryOp),
    Binary(ast::BinaryOp),
    /// Pop the value and record it as the program's completion value.
    StoreLast,
    Jump(u32),
    /// Pop; jump when falsy.
    JumpIfFalse(u32),
    /// Pop; jump when truthy (`do-while`'s back edge).
    JumpIfTruthyPop(u32),
    /// Keep the value; jump when it is falsy — `&&`'s short circuit.
    JumpIfFalsyKeep(u32),
    /// Keep the value; jump when it is truthy — `||`'s short circuit.
    JumpIfTruthyKeep(u32),
    /// Keep the value; jump when it is not null or undefined — `??`.
    JumpIfNotNullishKeep(u32),
    /// Pop the key, then the object, and push `get_member(object, key)`.
    GetMember,
    /// Pop the value, then the key, then the object, and write the member. The
    /// value goes back on the stack: an assignment answers what it stored.
    SetMember,
    /// Pop `argc` arguments, then the callee; call it with no receiver.
    Call { argc: u16, line: u32 },
    /// Pop `argc` arguments, then the key, then the receiver; call the member
    /// with the receiver as `this`.
    CallMember { argc: u16, line: u32 },
    Halt,
}

/// A compiled program: instructions, literal constants and binding names.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub(crate) code: Vec<Instr>,
    pub(crate) constants: Vec<Value>,
    pub(crate) names: Vec<String>,
    /// Number of local slots the program needs.
    pub(crate) slots: usize,
    /// The top-level function declarations of the program, in source order.
    ///
    /// They are instantiated by the walker's own hoist before the first
    /// instruction runs, so a call above the declaration sees the same object
    /// a tree-walked program would, and the chunk reaches it by name.
    pub(crate) functions: Vec<ast::Stmt>,
}

impl Chunk {
    /// Number of instructions, for a test that must not pass on an empty chunk.
    pub fn len(&self) -> usize {
        self.code.len()
    }

    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }
}

/// Compile `program`, or answer `None` when one of its nodes is outside the
/// subset. The answer is all-or-nothing on purpose (see the module docs).
pub fn compile(program: &ast::Program) -> Option<Chunk> {
    compiler::compile(program)
}
