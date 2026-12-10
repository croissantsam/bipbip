//! AST → bytecode. Every `None` is a construct outside the subset and sends
//! the whole program back to the tree walker (see the parent module's docs).

use std::collections::HashMap;

use crate::ast::*;
use crate::value::Value;

use super::{Chunk, Instr};

/// One enclosing loop, innermost last.
struct Loop {
    /// Jump instructions that `break` emitted; they are patched to the loop end.
    breaks: Vec<usize>,
    /// Jump instructions that `continue` emitted before the target was known.
    continues: Vec<usize>,
    /// Where `continue` goes, once it is known. A `while` knows its test
    /// before its body is compiled; a `do-while` learns it afterwards.
    continue_target: Option<u32>,
    /// A `NoScopeBlock`: `continue` resumes at the *next statement* (the loop
    /// update the parser put after the body), not at the loop head.
    resume: bool,
}

pub(super) fn compile(program: &Program) -> Option<Chunk> {
    // What the walker's own hoist must instantiate before the first instruction:
    // function declarations and `var` bindings. A top-level function declaration
    // is not code here; the chunk reaches it by name.
    let hoist: Vec<Stmt> = program
        .body
        .iter()
        .filter(|stmt| {
            matches!(stmt, Stmt::FunctionDecl { .. })
                || matches!(stmt, Stmt::VarDecl { kind: VarKind::Var, .. })
        })
        .cloned()
        .collect();
    // A function declared here, or a function or arrow expression, captures an
    // environment. The chunk has none of its own, so in that case the program's
    // bindings go into the global environment — the very environment the walker
    // builds the closure with — and a callee reads the same binding it would
    // under the walker.
    let builds_functions = program.body.iter().any(stmt_builds_function);
    // One global environment cannot hold a block scope: a `let` inside a block
    // must be able to shadow an outer name of the same value. A program with
    // such a declaration therefore stays on the walker instead of running with
    // different shadowing.
    if builds_functions && has_nested_lexical(&program.body) {
        return None;
    }
    let globals = builds_functions;
    let mut c = Compiler::new(globals);
    if !globals {
        // `var` is function-scoped: the parser's desugaring can put a `var`
        // inside a block, so slot 0 (the program's frame) must know it up front.
        c.hoist(&program.body);
    }
    for stmt in &program.body {
        if matches!(stmt, Stmt::FunctionDecl { .. }) {
            continue;
        }
        c.stmt(stmt)?;
    }
    c.emit(Instr::Halt);
    Some(Chunk {
        code: c.code,
        constants: c.constants,
        names: c.names,
        slots: c.slots,
        hoist,
        closures: c.closures,
    })
}

/// Does this statement declare a function, or contain a function or arrow
/// expression? Unknown statements answer true: the global mode they select is
/// only slower, never wrong, and an unsupported statement refuses the program
/// in `Compiler::stmt` regardless.
fn stmt_builds_function(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::FunctionDecl { .. } => true,
        Stmt::Expr(e) => expr_builds_function(e),
        Stmt::VarDecl { init, .. } => init.as_ref().is_some_and(expr_builds_function),
        Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => inner.iter().any(stmt_builds_function),
        Stmt::If {
            test,
            consequent,
            alternate,
        } => {
            expr_builds_function(test)
                || stmt_builds_function(consequent)
                || alternate.as_ref().is_some_and(|a| stmt_builds_function(a))
        }
        Stmt::While { test, body } => expr_builds_function(test) || stmt_builds_function(body),
        Stmt::DoWhile { body, test } => expr_builds_function(test) || stmt_builds_function(body),
        Stmt::Return(value) => value.as_ref().is_some_and(expr_builds_function),
        Stmt::Empty | Stmt::Break(_) | Stmt::Continue(_) => false,
        // Anything else is refused by `stmt` anyway; saying it may build a
        // function only changes which mode the refusal is decided in.
        _ => true,
    }
}

fn expr_builds_function(e: &Expr) -> bool {
    match e {
        Expr::Function { .. } | Expr::Arrow { .. } => true,
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            expr_builds_function(left) || expr_builds_function(right)
        }
        Expr::Comma(a, b) => expr_builds_function(a) || expr_builds_function(b),
        Expr::Unary { expr, .. } | Expr::Await(expr) | Expr::Yield(expr) => {
            expr_builds_function(expr)
        }
        Expr::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_builds_function(test)
                || expr_builds_function(consequent)
                || expr_builds_function(alternate)
        }
        Expr::Assign { target, value, .. } => {
            expr_builds_function(target) || expr_builds_function(value)
        }
        Expr::Member {
            object, property, ..
        } => expr_builds_function(object) || expr_builds_function(property),
        Expr::Call { callee, args, .. } => {
            expr_builds_function(callee) || args.iter().any(expr_builds_function)
        }
        Expr::New { callee, args } => {
            expr_builds_function(callee) || args.iter().any(expr_builds_function)
        }
        Expr::Array(items) => items.iter().flatten().any(expr_builds_function),
        Expr::Object(props) => props.iter().any(|(_, v)| expr_builds_function(v)),
        // A literal or a name holds no function, so `const f = 1; ...` keeps the
        // cheaper slot mode.
        Expr::Number(_)
        | Expr::String(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Undefined
        | Expr::Ident(_)
        | Expr::IdentAt(..)
        | Expr::This
        | Expr::Template(_) => false,
        _ => true,
    }
}

/// Does a `let`/`const` sit inside a block of this program? Those need a scope
/// of their own, which the global environment cannot give them.
fn has_nested_lexical(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        // A declaration directly in the program body lives in the global env.
        Stmt::VarDecl { .. } => false,
        Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => inner.iter().any(nested_lexical),
        Stmt::If {
            consequent,
            alternate,
            ..
        } => {
            nested_lexical(consequent)
                || alternate.as_ref().is_some_and(|a| nested_lexical(a))
        }
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } => nested_lexical(body),
        // A statement the tier cannot compile refuses the program later; it
        // never reaches global mode, so it carries no block scope here.
        _ => false,
    })
}

fn nested_lexical(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::VarDecl { kind, .. } => *kind != VarKind::Var,
        Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => inner.iter().any(nested_lexical),
        Stmt::If {
            consequent,
            alternate,
            ..
        } => {
            nested_lexical(consequent)
                || alternate.as_ref().is_some_and(|a| nested_lexical(a))
        }
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } => nested_lexical(body),
        _ => false,
    }
}


struct Compiler {
    code: Vec<Instr>,
    constants: Vec<Value>,
    names: Vec<String>,
    /// Deduplicates a name used by both a load and a store.
    name_index: HashMap<String, u32>,
    slots: usize,
    /// Lexical scopes, outermost first. Slot 0 holds the program's `var`s.
    scopes: Vec<HashMap<String, u16>>,
    loops: Vec<Loop>,
    /// Bindings live in the global environment, so a closure can see them.
    /// Set for a program that declares or builds a function.
    globals: bool,
    /// Function expressions and arrows the program builds.
    closures: Vec<Expr>,
}

impl Compiler {
    fn new(globals: bool) -> Self {
        Compiler {
            code: Vec::new(),
            constants: Vec::new(),
            names: Vec::new(),
            name_index: HashMap::new(),
            slots: 0,
            scopes: vec![HashMap::new()],
            loops: Vec::new(),
            globals,
            closures: Vec::new(),
        }
    }

    // ----- emission -----

    fn emit(&mut self, instr: Instr) {
        self.code.push(instr);
    }

    /// Emit a jump whose target is not known yet and answer its index.
    fn emit_jump(&mut self, instr: Instr) -> usize {
        self.code.push(instr);
        self.code.len() - 1
    }

    fn here(&self) -> u32 {
        self.code.len() as u32
    }

    fn patch(&mut self, at: usize, target: u32) -> Option<()> {
        match self.code.get_mut(at)? {
            Instr::Jump(t)
            | Instr::JumpIfFalse(t)
            | Instr::JumpIfTruthyPop(t)
            | Instr::JumpIfFalsyKeep(t)
            | Instr::JumpIfTruthyKeep(t)
            | Instr::JumpIfNotNullishKeep(t) => {
                *t = target;
                Some(())
            }
            _ => None,
        }
    }

    fn patch_all(&mut self, jumps: &[usize], target: u32) -> Option<()> {
        for at in jumps {
            self.patch(*at, target)?;
        }
        Some(())
    }

    fn constant(&mut self, v: Value) -> Option<()> {
        let idx = u32::try_from(self.constants.len()).ok()?;
        self.constants.push(v);
        self.emit(Instr::Const(idx));
        Some(())
    }

    fn name(&mut self, name: &str) -> Option<u32> {
        if let Some(idx) = self.name_index.get(name) {
            return Some(*idx);
        }
        let idx = u32::try_from(self.names.len()).ok()?;
        self.names.push(name.to_string());
        self.name_index.insert(name.to_string(), idx);
        Some(idx)
    }

    // ----- slots -----

    fn new_slot(&mut self) -> Option<u16> {
        let slot = u16::try_from(self.slots).ok()?;
        self.slots += 1;
        Some(slot)
    }

    fn resolve(&self, name: &str) -> Option<u16> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }

    fn declare_here(&mut self, name: &str) -> Option<u16> {
        let scope = self.scopes.last()?;
        if let Some(slot) = scope.get(name) {
            return Some(*slot);
        }
        let slot = self.new_slot()?;
        self.scopes.last_mut()?.insert(name.to_string(), slot);
        Some(slot)
    }

    /// Declare a `var` in the program's frame (slot 0), where the walker's
    /// hoist puts it.
    fn declare_var(&mut self, name: &str) -> Option<u16> {
        let scope = self.scopes.first()?;
        if let Some(slot) = scope.get(name) {
            return Some(*slot);
        }
        let slot = self.new_slot()?;
        self.scopes.first_mut()?.insert(name.to_string(), slot);
        Some(slot)
    }

    /// Find, or create, the slot of a `var` name without emitting code.
    fn hoist_name(&mut self, name: &str) -> Option<()> {
        if self.scopes.first()?.contains_key(name) {
            return Some(());
        }
        let slot = self.new_slot()?;
        self.scopes.first_mut()?.insert(name.to_string(), slot);
        Some(())
    }

    /// Walk the statements a supported program can contain and give every
    /// `var` its frame slot. A construct outside the subset is left alone: the
    /// statement compiler refuses it, so the program never runs here.
    fn hoist(&mut self, body: &[Stmt]) -> Option<()> {
        for stmt in body {
            match stmt {
                Stmt::VarDecl { name, kind: VarKind::Var, .. } => self.hoist_name(name)?,
                Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => self.hoist(inner)?,
                Stmt::If { consequent, alternate, .. } => {
                    self.hoist(std::slice::from_ref(consequent.as_ref()))?;
                    if let Some(a) = alternate {
                        self.hoist(std::slice::from_ref(a.as_ref()))?;
                    }
                }
                Stmt::While { body, .. } | Stmt::DoWhile { body, .. } => {
                    self.hoist(std::slice::from_ref(body.as_ref()))?;
                }
                _ => {}
            }
        }
        Some(())
    }

    /// The innermost real loop (a `NoScopeBlock` marker is not one).
    fn loop_index(&self) -> Option<usize> {
        self.loops.iter().rposition(|l| !l.resume)
    }

    // ----- statements -----

    fn stmt(&mut self, stmt: &Stmt) -> Option<()> {
        match stmt {
            Stmt::Empty => Some(()),
            Stmt::Expr(e) => {
                self.expr(e)?;
                self.emit(Instr::StoreLast);
                Some(())
            }
            Stmt::VarDecl { name, init, kind } => {
                // `var x;` without an initializer only declares: the hoisted
                // slot keeps the value an earlier assignment gave it, as the
                // walker does.
                if *kind == VarKind::Var && init.is_none() {
                    return Some(());
                }
                if self.globals {
                    // The name lives in the global environment, like a script's
                    // top-level binding under the walker, so a closure built
                    // here reads the same one.
                    match init {
                        Some(e) => self.expr(e)?,
                        None => self.emit(Instr::Undefined),
                    }
                    let idx = self.name(name)?;
                    self.emit(Instr::StoreGlobal { name: idx, offset: 0 });
                    return Some(());
                }
                let slot = match kind {
                    VarKind::Var => self.declare_var(name)?,
                    _ => self.declare_here(name)?,
                };
                match init {
                    Some(e) => self.expr(e)?,
                    None => self.emit(Instr::Undefined),
                }
                self.emit(Instr::StoreSlot(slot));
                Some(())
            }
            Stmt::Block(body) => {
                self.scopes.push(HashMap::new());
                for s in body {
                    self.stmt(s)?;
                }
                self.scopes.pop()?;
                Some(())
            }
            Stmt::NoScopeBlock(body) => self.no_scope_block(body),
            Stmt::If { test, consequent, alternate } => {
                self.expr(test)?;
                let to_else = self.emit_jump(Instr::JumpIfFalse(0));
                self.stmt(consequent)?;
                match alternate {
                    Some(alt) => {
                        let to_end = self.emit_jump(Instr::Jump(0));
                        let mid = self.here();
                        self.patch(to_else, mid)?;
                        self.stmt(alt)?;
                        let end = self.here();
                        self.patch(to_end, end)
                    }
                    None => {
                        let end = self.here();
                        self.patch(to_else, end)
                    }
                }
            }
            Stmt::While { test, body } => {
                let top = self.here();
                self.expr(test)?;
                let to_end = self.emit_jump(Instr::JumpIfFalse(0));
                self.loops.push(Loop {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    continue_target: Some(top),
                    resume: false,
                });
                self.stmt(body)?;
                self.emit(Instr::Jump(top));
                let end = self.here();
                self.patch(to_end, end)?;
                let ctx = self.loops.pop()?;
                self.patch_all(&ctx.breaks, end)?;
                self.patch_all(&ctx.continues, top)
            }
            Stmt::DoWhile { body, test } => {
                let top = self.here();
                self.loops.push(Loop {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    continue_target: None,
                    resume: false,
                });
                self.stmt(body)?;
                // `continue` re-tests, so its target is here, not the body top.
                let test_pc = self.here();
                let waiting = {
                    let ctx = self.loops.last_mut()?;
                    ctx.continue_target = Some(test_pc);
                    std::mem::take(&mut ctx.continues)
                };
                self.patch_all(&waiting, test_pc)?;
                self.expr(test)?;
                self.emit(Instr::JumpIfTruthyPop(top));
                let end = self.here();
                let ctx = self.loops.pop()?;
                self.patch_all(&ctx.breaks, end)?;
                self.patch_all(&ctx.continues, test_pc)
            }
            Stmt::Break(label) => {
                // A label would target a loop this compiler does not track.
                if label.is_some() {
                    return None;
                }
                let idx = self.loop_index()?;
                let at = self.emit_jump(Instr::Jump(0));
                self.loops[idx].breaks.push(at);
                Some(())
            }
            Stmt::Continue(label) => {
                if label.is_some() {
                    return None;
                }
                let last = self.loops.len().checked_sub(1)?;
                if self.loops[last].resume {
                    // The rest of the desugared body is the loop's update.
                    let at = self.emit_jump(Instr::Jump(0));
                    self.loops[last].continues.push(at);
                    return Some(());
                }
                match self.loops[last].continue_target {
                    Some(t) => {
                        self.emit(Instr::Jump(t));
                        Some(())
                    }
                    None => {
                        let at = self.emit_jump(Instr::Jump(0));
                        self.loops[last].continues.push(at);
                        Some(())
                    }
                }
            }
            _ => None,
        }
    }

    /// A group of statements with no scope of its own, where a `continue` must
    /// run the statements after it (the parser's `for` update) before the loop
    /// jumps back.
    fn no_scope_block(&mut self, body: &[Stmt]) -> Option<()> {
        self.loops.push(Loop {
            breaks: Vec::new(),
            continues: Vec::new(),
            continue_target: None,
            resume: true,
        });
        for s in body {
            let idx = self.loops.len() - 1;
            self.loops[idx].continues.clear();
            self.stmt(s)?;
            // A `continue` inside statement k resumes at the next statement.
            let next = self.here();
            let waiting = std::mem::take(&mut self.loops[idx].continues);
            self.patch_all(&waiting, next)?;
        }
        let end = self.here();
        let ctx = self.loops.pop()?;
        self.patch_all(&ctx.continues, end)
    }

    // ----- expressions -----

    fn expr(&mut self, expr: &Expr) -> Option<()> {
        match expr {
            Expr::Number(n) => self.constant(Value::Number(*n)),
            Expr::String(s) => self.constant(Value::string(s.clone())),
            Expr::Bool(b) => self.constant(Value::Bool(*b)),
            Expr::Null => self.constant(Value::Null),
            Expr::Undefined => {
                self.emit(Instr::Undefined);
                Some(())
            }
            Expr::Ident(name) => self.load(name, 0),
            Expr::IdentAt(name, off) => self.load(name, u32::try_from(*off).ok()?),
            Expr::Unary { op, expr } => self.unary(*op, expr),
            Expr::Binary { op, left, right } => {
                // `in` and `instanceof` go through member/prototype helpers the
                // walker owns; a bytecode copy would be a second semantics.
                if matches!(op, BinaryOp::In | BinaryOp::InstanceOf) {
                    return None;
                }
                self.expr(left)?;
                self.expr(right)?;
                self.emit(Instr::Binary(*op));
                Some(())
            }
            Expr::Logical { op, left, right } => {
                self.expr(left)?;
                let jump = match op {
                    LogicalOp::And => Instr::JumpIfFalsyKeep(0),
                    LogicalOp::Or => Instr::JumpIfTruthyKeep(0),
                    LogicalOp::Coalesce => Instr::JumpIfNotNullishKeep(0),
                };
                let short = self.emit_jump(jump);
                self.emit(Instr::Pop);
                self.expr(right)?;
                let end = self.here();
                self.patch(short, end)
            }
            Expr::Comma(left, right) => {
                self.expr(left)?;
                self.emit(Instr::Pop);
                self.expr(right)
            }
            Expr::Conditional { test, consequent, alternate } => {
                self.expr(test)?;
                let to_else = self.emit_jump(Instr::JumpIfFalse(0));
                self.expr(consequent)?;
                let to_end = self.emit_jump(Instr::Jump(0));
                let mid = self.here();
                self.patch(to_else, mid)?;
                self.expr(alternate)?;
                let end = self.here();
                self.patch(to_end, end)
            }
            Expr::Assign { op, target, value } => self.assign(*op, target, value),
            Expr::Member {
                object,
                property,
                computed,
            } => {
                self.expr(object)?;
                self.member_key(property, *computed)?;
                self.emit(Instr::GetMember);
                Some(())
            }
            Expr::Call { callee, args, line } => self.call(callee, args, *line),
            Expr::Function { .. } | Expr::Arrow { .. } => {
                // The walker builds the closure and captures the environment the
                // chunk runs in; that is the walker's own environment only in
                // global mode.
                if !self.globals {
                    return None;
                }
                let idx = u32::try_from(self.closures.len()).ok()?;
                self.closures.push(expr.clone());
                self.emit(Instr::MakeClosure(idx));
                Some(())
            }
            _ => None,
        }
    }

    /// Push the key of a member read or write: the property expression when the
    /// access is computed, or the literal name of a dotted one.
    fn member_key(&mut self, property: &Expr, computed: bool) -> Option<()> {
        if computed {
            return self.expr(property);
        }
        match property {
            Expr::String(name) => self.constant(Value::string(name.clone())),
            // A dotted access the parser did not resolve to a name is not a
            // member this compiler knows how to key.
            _ => None,
        }
    }

    /// A call: the method form pushes the receiver and its key first, so the
    /// arguments are evaluated with the receiver already known — the order the
    /// walker uses, where a getter runs after the arguments.
    fn call(&mut self, callee: &Expr, args: &[Expr], line: u32) -> Option<()> {
        let argc = u16::try_from(args.len()).ok()?;
        if let Expr::Member {
            object,
            property,
            computed,
        } = callee
        {
            // The walker special-cases these three on a host node before any
            // member lookup; a bytecode copy of that would be a second
            // semantics, so such a program stays on the walker.
            if !*computed {
                if let Expr::String(name) = property.as_ref() {
                    if matches!(name.as_str(), "dispatchEvent" | "click" | "attachShadow") {
                        return None;
                    }
                }
            }
            self.expr(object)?;
            self.member_key(property, *computed)?;
            for arg in args {
                self.expr(arg)?;
            }
            self.emit(Instr::CallMember { argc, line });
            return Some(());
        }
        // A dynamic import is the walker's own construct: its promise settles
        // synchronously and the walker drains microtasks once at the end of
        // `run`, with a trailing `Ident`/`Member` completion re-read after the
        // drain (`docs/standards/js.md`). Those rules are not the tier's, so a
        // program that imports dynamically stays where it works.
        if matches!(callee, Expr::Ident(name) | Expr::IdentAt(name, _) if name == "import") {
            return None;
        }
        self.expr(callee)?;
        for arg in args {
            self.expr(arg)?;
        }
        self.emit(Instr::Call { argc, line });
        Some(())
    }

    fn load(&mut self, name: &str, offset: u32) -> Option<()> {
        match self.resolve(name) {
            Some(slot) => {
                self.emit(Instr::LoadSlot(slot));
                Some(())
            }
            None => {
                // Not declared anywhere in the program: the walker reads it as
                // a global, and `eval_ident` reports the same error at the same
                // offset when it is missing.
                let name = self.name(name)?;
                self.emit(Instr::LoadGlobal { name, offset });
                Some(())
            }
        }
    }

    /// Pop the value and store it, leaving it on the stack as the assignment's
    /// result.
    fn store(&mut self, name: &str, offset: u32, slot: Option<u16>) -> Option<()> {
        self.emit(Instr::Dup);
        match slot {
            Some(slot) => self.emit(Instr::StoreSlot(slot)),
            None => {
                let name = self.name(name)?;
                self.emit(Instr::StoreGlobal { name, offset });
            }
        }
        Some(())
    }

    fn unary(&mut self, op: UnaryOp, inner: &Expr) -> Option<()> {
        // `delete` targets a member; `delete name` is a `true` no-op the walker
        // answers — a node this compiler does not carry.
        if op == UnaryOp::Delete {
            return None;
        }
        // `typeof` of an unresolvable name answers "undefined" instead of
        // throwing, so such a name cannot become a plain global load here.
        if op == UnaryOp::Typeof {
            if let Expr::Ident(name) | Expr::IdentAt(name, _) = inner {
                self.resolve(name)?;
            }
        }
        self.expr(inner)?;
        self.emit(Instr::Unary(op));
        Some(())
    }

    fn assign(&mut self, op: AssignOp, target: &Expr, value: &Expr) -> Option<()> {
        // The walker resolves a member target (object, then key) before it
        // evaluates the value, so a side effect in either sees the same order
        // here. A compound assignment to a member is left to the walker: it
        // reads the target back, which a second stack copy would have to model.
        if let Expr::Member {
            object,
            property,
            computed,
        } = target
        {
            if !matches!(op, AssignOp::Assign) {
                return None;
            }
            self.expr(object)?;
            self.member_key(property, *computed)?;
            self.expr(value)?;
            // `SetMember` writes and leaves the value on the stack: the
            // assignment's value is the assignment's result.
            self.emit(Instr::SetMember);
            return Some(());
        }
        let (name, offset) = match target {
            Expr::Ident(name) => (name.as_str(), 0u32),
            Expr::IdentAt(name, off) => (name.as_str(), u32::try_from(*off).ok()?),
            // A destructuring target needs the walker's resolution.
            _ => return None,
        };
        let slot = self.resolve(name);
        match op {
            AssignOp::Assign => {
                self.expr(value)?;
                self.store(name, offset, slot)
            }
            // `||=`/`&&=`/`??=` keep the target's value and may skip the
            // right-hand side; their control flow is the walker's.
            AssignOp::Or | AssignOp::And | AssignOp::Coalesce => None,
            other => {
                let binary = match other {
                    AssignOp::Add => BinaryOp::Add,
                    AssignOp::Sub => BinaryOp::Sub,
                    AssignOp::Mul => BinaryOp::Mul,
                    AssignOp::Div => BinaryOp::Div,
                    AssignOp::Mod => BinaryOp::Mod,
                    AssignOp::Xor => BinaryOp::BitXor,
                    AssignOp::BitOr => BinaryOp::BitOr,
                    AssignOp::BitAnd => BinaryOp::BitAnd,
                    AssignOp::Shl => BinaryOp::Shl,
                    AssignOp::Shr => BinaryOp::Shr,
                    AssignOp::UShr => BinaryOp::UShr,
                    AssignOp::Pow => BinaryOp::Pow,
                    _ => return None,
                };
                // The walker evaluates the right-hand side *before* it reads the
                // target, so the log order of a side effect matches. The operator
                // wants the target on the left, so the two swap places: without
                // it `x <<= 3` would compute `3 << x`.
                self.expr(value)?;
                self.load(name, offset)?;
                self.emit(Instr::Swap);
                self.emit(Instr::Binary(binary));
                self.store(name, offset, slot)
            }
        }
    }
}
