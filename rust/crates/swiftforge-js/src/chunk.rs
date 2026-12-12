//! The bytecode `Chunk` and its instruction set.
//!
//! Why here: `Function::Bytecode` holds a `Chunk`, so the value model names the
//! type. `Chunk` lives outside the interpreter (ADR 0076 step 3) so `value.rs`
//! names no `runtime` type. `runtime::bytecode` re-exports both types, so the
//! compiler, the VM and every `crate::runtime::bytecode::…` path keep working.

use crate::ast;
use crate::value::Value;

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
    /// Push a compiled function built from `functions[i]`, capturing this
    /// frame's environment. A call to it pushes a frame (ADR 0050 step 1).
    MakeFunction(u32),
    /// Push `this` of the current frame.
    This,
    /// Pop the return value, leave the frame, and push it onto the caller's
    /// operand stack (or answer it, when no caller is left).
    Return,
    Halt,
}

/// A compiled program: instructions, literal constants and binding names.
///
/// Not `Clone`: a chunk is shared by reference from the moment the compiler
/// answers it. Copying one per run is the cost this type exists to avoid.
#[derive(Debug)]
pub struct Chunk {
    pub(crate) code: Vec<Instr>,
    pub(crate) constants: Vec<Value>,
    pub(crate) names: Vec<String>,
    /// Number of local slots the program needs.
    pub(crate) slots: usize,
    /// The top-level statements the walker's hoist must see before the first
    /// instruction: function declarations and `var` bindings.
    ///
    /// They are instantiated by the walker's own hoist, so a call above the
    /// declaration sees the same object a tree-walked program would, and a
    /// `var x;` with no initializer keeps whatever value an earlier assignment
    /// gave it, as the walker does.
    pub(crate) hoist: Vec<ast::Stmt>,
    /// Where the trailing pure expression of the program starts, when `run`
    /// must re-read it after the microtask drain as the tree walker does. The
    /// VM re-runs that instruction range in the same slots.
    pub(crate) trailing_read: Option<u32>,
    /// The function bodies this chunk builds, each a chunk of its own.
    pub(crate) functions: Vec<std::rc::Rc<Chunk>>,
    /// Name of the function this chunk is the body of (`None` for a program).
    pub(crate) name: Option<std::rc::Rc<str>>,
    /// How many leading slots hold the parameters.
    pub(crate) params: u16,
    /// Whether the body is strict, so an empty receiver keeps `this`
    /// undefined instead of becoming the global object.
    pub(crate) strict: bool,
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
