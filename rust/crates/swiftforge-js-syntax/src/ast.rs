//! AST node definitions.

/// A program: a list of statements.
#[derive(Debug, Clone)]
pub struct Program {
    pub body: Vec<Stmt>,
}

/// Declaration kind: `var` (function-scoped, hoisted) vs `let`/`const`
/// (block-scoped, not hoisted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Let,
    Const,
}

/// Statements.
#[derive(Debug, Clone)]
pub enum Stmt {
    Expr(Expr),
    /// let/const/var declaration with a single binding (M2 subset).
    VarDecl {
        name: String,
        init: Option<Expr>,
        kind: VarKind,
    },
    Return(Option<Expr>),
    If {
        test: Expr,
        consequent: Box<Stmt>,
        alternate: Option<Box<Stmt>>,
    },
    While {
        test: Expr,
        body: Box<Stmt>,
    },
    /// `switch (expr) { case e: ...; default: ... }`. `None` is `default`.
    Switch {
        discriminant: Expr,
        cases: Vec<(Option<Expr>, Vec<Stmt>)>,
    },
    DoWhile {
        body: Box<Stmt>,
        test: Expr,
    },
    /// `with (object) stmt`: names the object has resolve to its properties.
    /// Underscore compiles every template to a `with` body, so Backbone's
    /// `_.template` needs it.
    With {
        object: Expr,
        body: Box<Stmt>,
    },
    ForOf {
        var: String,
        kind: Option<VarKind>,
        iterable: Expr,
        body: Box<Stmt>,
    },
    ForIn {
        var: String,
        kind: Option<VarKind>,
        object: Expr,
        body: Box<Stmt>,
    },
    Block(Vec<Stmt>),
    /// A group of statements inserted by parser desugaring (multi-declarator
    /// `var`, classic `for`) that must NOT introduce a new lexical scope.
    NoScopeBlock(Vec<Stmt>),
    FunctionDecl {
        name: String,
        /// Shared so hoisting a declaration into an environment is a refcount
        /// bump, not a deep copy of the function's entire body.
        params: std::rc::Rc<Vec<String>>,
        body: std::rc::Rc<Vec<Stmt>>,
        async_: bool,
        /// `function*`: calling one builds a resumable generator object.
        generator: bool,
    },
    Throw(Expr),
    /// `break` (unlabeled) or `break label`.
    Break(Option<String>),
    /// `continue` (unlabeled) or `continue label`.
    Continue(Option<String>),
    /// Labeled statement `label: stmt`.
    Labeled(String, Box<Stmt>),
    Try {
        try_block: Vec<Stmt>,
        catch_param: Option<String>,
        catch_block: Option<Vec<Stmt>>,
        finally_block: Option<Vec<Stmt>>,
    },
    Empty,
    /// `import ... from 'spec'` — M4 subset: named + default + namespace.
    Import {
        spec: String,
        bindings: ImportBindings,
    },
    /// `export ...` — M4 subset.
    Export(ExportKind),
}

/// Import binding forms.
#[derive(Debug, Clone)]
pub enum ImportBindings {
    /// `import 'spec'` (side-effect only).
    None,
    /// `import defaultName from 'spec'`.
    Default(String),
    /// `import { a, b as c } from 'spec'`.
    Named(Vec<(String, String)>),
    /// `import * as ns from 'spec'`.
    Namespace(String),
}

/// Export forms.
#[derive(Debug, Clone)]
pub enum ExportKind {
    /// `export function f(){}` / `export let x = ...`.
    Decl(Box<Stmt>),
    /// `export { a, b as c }`.
    Named(Vec<(String, String, usize)>),
    /// `export default <expr>`.
    Default(Expr),
}

/// Expressions.
#[derive(Debug, Clone)]
pub enum Expr {
    Number(f64),
    /// A BigInt literal, as its digits with any radix prefix and no `n`
    /// suffix (`123`, `0x1f`). The run time builds the value, so the front end
    /// keeps no integer of its own.
    BigInt(String),
    String(String),
    Bool(bool),
    Null,
    Undefined,
    Ident(String),
    /// Identifier with its source byte offset (for diagnostics).
    IdentAt(String, usize),
    This,
    Array(Vec<Option<Expr>>),
    Object(Vec<(String, Expr)>),
    Function {
        name: Option<String>,
        /// A method (`{ m() {} }`, a class method): it has a name, but no
        /// self-binding inside its body, so `{ c() { return c; } }` reads an
        /// outer `c` just as JS does. Only a named function *expression*
        /// binds its own name.
        is_method: bool,
        params: Vec<String>,
        body: Vec<Stmt>,
        async_: bool,
        generator: bool,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Update {
        op: UpdateOp,
        prefix: bool,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Logical {
        op: LogicalOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// The comma operator: evaluate left, return right.
    Comma(Box<Expr>, Box<Expr>),
    Assign {
        op: AssignOp,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    Conditional {
        test: Box<Expr>,
        consequent: Box<Expr>,
        alternate: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        line: u32,
    },
    /// `fn?.()` — call only when the callee is not null/undefined.
    OptionalCall {
        callee: Box<Expr>,
        args: Vec<Expr>,
        line: u32,
    },
    Member {
        object: Box<Expr>,
        property: Box<Expr>,
        computed: bool,
    },
    OptionalChain {
        object: Box<Expr>,
        property: Box<Expr>,
        computed: bool,
    },
    New {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Arrow {
        params: Vec<String>,
        body: Box<ArrowBody>,
        async_: bool,
    },
    Await(Box<Expr>),
    Yield(Box<Expr>),
    Template(Vec<TemplatePart>),
    Spread(Box<Expr>),
}

/// An arrow function body: either an expression or a block.
#[derive(Debug, Clone)]
pub enum ArrowBody {
    Expr(Expr),
    Block(Vec<Stmt>),
}

/// A template literal part: literal text or a substitution expression.
#[derive(Debug, Clone)]
pub enum TemplatePart {
    Literal(String),
    Expr(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnaryOp {
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    EqEq,
    EqEqEq,
    NotEq,
    NotEqEq,
    Lt,
    Gt,
    LtEq,
    GtEq,
    BitAnd,
    BitOr,
    BitXor,
    UShr,
    Shl,
    Shr,
    Pow,
    In,
    InstanceOf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LogicalOp {
    And,
    Or,
    Coalesce,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Xor,
    BitOr,
    BitAnd,
    Shl,
    Shr,
    UShr,
    Pow,
    Coalesce,
    Or,
    And,
}