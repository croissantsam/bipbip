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
//! `&&`/`||`/`??`, the conditional and comma operators, `=` and the arithmetic
//! compound assignments, `var`/`let`/`const` declarations, `if`/`else`,
//! `while`, `do-while`, `for` (the parser desugars it), blocks, and unlabeled
//! `break`/`continue`.
//!
//! Everything else — any call, member access, object/array/function literal,
//! `new`, `delete`, `in`, `instanceof`, `++`/`--`, the logical assignments,
//! `try`, `switch`, a label, `for..in`/`for..of`, `with`, a module, a
//! generator, `await`/`yield` — keeps the program on the tree walker. See
//! `docs/standards/js.md` for the row this fills.
//!
//! Limits, stated because they matter: locals live in one frame of slots per
//! program, so two iterations of a loop share a slot — invisible here only
//! because no closure can be created inside the subset. The frame is a flat
//! `Vec<Value>`, not a traced root set, so ADR 0042 step 2 is only partially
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
