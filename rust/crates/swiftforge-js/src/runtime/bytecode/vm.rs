//! The executor: one loop over the chunk's instructions, with an operand stack
//! whose values are the engine's ordinary reference-counted `Value`s.
//!
//! Every operator goes through the tree walker's own helper, so agreement is by
//! construction and only the control flow is new. Errors are ordinary
//! `Error`s: a `ReferenceError` from a missing global carries the same offset
//! the walker reports, because both ask `eval_ident`.

use crate::ast::{BinaryOp, UnaryOp};
use crate::error::{Error, Result};
use crate::runtime::objects::unboxed;
use crate::runtime::Interpreter;
use crate::value::{apply_unary, to_property_key, Value};

use super::{Chunk, Instr};

impl<'a> Interpreter<'a> {
    /// Run a compiled chunk in the global scope, answering the program's
    /// completion value: the value of its last expression statement.
    ///
    /// This is the bytecode tier's entry point, not yet `run`'s default path
    /// (see `docs/standards/js.md`): `run` keeps using the tree walker until
    /// the tier covers calls and member access.
    pub fn run_bytecode(&mut self, chunk: &Chunk) -> Result<Value> {
        let env = self.global.clone();
        // The walker's own hoist instantiates each top-level declaration in the
        // global scope before the first statement runs, so a call above the
        // declaration sees the same function object, and a `var x;` with no
        // initializer keeps the value an earlier assignment gave it. This is the
        // same call `run_in` makes for a tree-walked program.
        for decl in &chunk.hoist {
            self.hoist_stmt(decl, &env);
        }
        let mut frame = vec![Value::Undefined; chunk.slots];
        let mut stack: Vec<Value> = Vec::with_capacity(16);
        let mut last = Value::Undefined;
        let mut pc = 0usize;
        while pc < chunk.code.len() {
            // Same watchdog granularity as the walker, which ticks per node.
            self.tick()?;
            let instr = chunk.code[pc];
            pc += 1;
            match instr {
                Instr::Const(idx) => {
                    let v = chunk
                        .constants
                        .get(idx as usize)
                        .cloned()
                        .ok_or_else(|| Error::new("bytecode: constant index out of range"))?;
                    stack.push(v);
                }
                Instr::Undefined => stack.push(Value::Undefined),
                Instr::LoadSlot(slot) => {
                    let v = frame
                        .get(slot as usize)
                        .cloned()
                        .ok_or_else(|| Error::new("bytecode: slot out of range"))?;
                    stack.push(v);
                }
                Instr::StoreSlot(slot) => {
                    let v = pop(&mut stack)?;
                    let cell = frame
                        .get_mut(slot as usize)
                        .ok_or_else(|| Error::new("bytecode: slot out of range"))?;
                    *cell = v;
                }
                Instr::LoadGlobal { name, offset } => {
                    let name = name_of(chunk, name)?;
                    let v = self.eval_ident(name, offset as usize, &env)?;
                    stack.push(v);
                }
                Instr::StoreGlobal { name, .. } => {
                    let v = pop(&mut stack)?;
                    let name = name_of(chunk, name)?;
                    let mut scope = env.borrow_mut();
                    if !scope.assign(name, v.clone()) {
                        // Sloppy mode: an assignment to an undeclared name
                        // creates a global binding, exactly as the walker's
                        // `write_target` does.
                        scope.define(name.to_string(), v);
                    }
                }
                Instr::Dup => {
                    let v = stack
                        .last()
                        .cloned()
                        .ok_or_else(|| Error::new("bytecode: operand stack underflow"))?;
                    stack.push(v);
                }
                Instr::Pop => {
                    pop(&mut stack)?;
                }
                Instr::Swap => {
                    let top = pop(&mut stack)?;
                    let next = pop(&mut stack)?;
                    stack.push(top);
                    stack.push(next);
                }
                Instr::Unary(op) => {
                    let v = pop(&mut stack)?;
                    let r = self.unary_value(op, v)?;
                    stack.push(r);
                }
                Instr::Binary(op) => {
                    let right = pop(&mut stack)?;
                    let left = pop(&mut stack)?;
                    let v = if op == BinaryOp::Add {
                        self.add_values(&left, &right)?
                    } else {
                        self.binary_values(op, &left, &right)?
                    };
                    stack.push(v);
                }
                Instr::StoreLast => {
                    let v = pop(&mut stack)?;
                    self.set_last(v.clone());
                    last = v;
                }
                Instr::Jump(target) => pc = jump_to(chunk, target)?,
                Instr::JumpIfFalse(target) => {
                    let v = pop(&mut stack)?;
                    if !v.is_truthy() {
                        pc = jump_to(chunk, target)?;
                    }
                }
                Instr::JumpIfTruthyPop(target) => {
                    let v = pop(&mut stack)?;
                    if v.is_truthy() {
                        pc = jump_to(chunk, target)?;
                    }
                }
                Instr::JumpIfFalsyKeep(target) => {
                    let v = peek(&stack)?;
                    if !v.is_truthy() {
                        pc = jump_to(chunk, target)?;
                    }
                }
                Instr::JumpIfTruthyKeep(target) => {
                    let v = peek(&stack)?;
                    if v.is_truthy() {
                        pc = jump_to(chunk, target)?;
                    }
                }
                Instr::JumpIfNotNullishKeep(target) => {
                    let v = peek(&stack)?;
                    if !matches!(v, Value::Null | Value::Undefined) {
                        pc = jump_to(chunk, target)?;
                    }
                }
                Instr::GetMember => {
                    let key = pop(&mut stack)?;
                    let object = pop(&mut stack)?;
                    let key = to_property_key(&key);
                    let v = self.get_member(&object, &key)?;
                    stack.push(v);
                }
                Instr::SetMember => {
                    let value = pop(&mut stack)?;
                    let key = pop(&mut stack)?;
                    let object = pop(&mut stack)?;
                    let key = to_property_key(&key);
                    // The write, then the value back on the stack: an assignment
                    // expression answers what it stored.
                    self.set_member(&object, &key, value.clone())?;
                    stack.push(value);
                }
                Instr::Call { argc, line } => {
                    let args = take_args(&mut stack, argc)?;
                    let callee = pop(&mut stack)?;
                    // The walker records where a call is made for its stack
                    // trace; the chunk carries the same line.
                    self.last_call_line = line;
                    self.last_call_offset = 0;
                    let v = self.call(callee, args)?;
                    stack.push(v);
                }
                Instr::CallMember { argc, line } => {
                    let args = take_args(&mut stack, argc)?;
                    let key = pop(&mut stack)?;
                    let receiver = pop(&mut stack)?;
                    let key = to_property_key(&key);
                    self.last_call_line = line;
                    self.last_call_offset = 0;
                    // The walker's order, exactly: the host's own method first,
                    // then the member lookup, then the call with the receiver
                    // as `this`. A method on a string or a number is found by
                    // `get_member` and called with that receiver, as there.
                    let v = match self.ctx.call_method(&receiver, &key, args.clone()) {
                        Some(result) => result?,
                        None => {
                            let f = self.get_member(&receiver, &key)?;
                            self.call_with_this(receiver, f, args)?
                        }
                    };
                    stack.push(v);
                }
                Instr::MakeClosure(idx) => {
                    let expr = chunk
                        .closures
                        .get(idx as usize)
                        .ok_or_else(|| Error::new("bytecode: closure index out of range"))?;
                    // The walker's evaluator builds the function, so its
                    // identity, `this` and parameter handling are the walker's.
                    let v = self.eval(expr, &env)?;
                    stack.push(v);
                }
                Instr::Halt => break,
            }
        }
        self.drain_microtasks()?;
        self.gc_safepoint();
        Ok(last)
    }

    /// A unary operator: the walker's rules, including the unboxing a numeric
    /// operator does before `ToNumber` (`-new Number(2)` is `-2`, `+new Date(0)`
    /// is its time value).
    fn unary_value(&mut self, op: UnaryOp, v: Value) -> Result<Value> {
        if matches!(op, UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot) {
            let v = unboxed(&v);
            let v = match &v {
                Value::Object(_) | Value::Function(_) | Value::Promise(_) => {
                    self.to_number_primitive(&v)?
                }
                _ => v,
            };
            apply_unary(op, &v)
        } else {
            apply_unary(op, &v)
        }
    }
}

/// Pop the `argc` arguments of a call, in source order: they were pushed left
/// to right, so the last one is on top.
fn take_args(stack: &mut Vec<Value>, argc: u16) -> Result<Vec<Value>> {
    let mut args = Vec::with_capacity(argc as usize);
    for _ in 0..argc {
        args.push(pop(stack)?);
    }
    args.reverse();
    Ok(args)
}

fn pop(stack: &mut Vec<Value>) -> Result<Value> {
    stack
        .pop()
        .ok_or_else(|| Error::new("bytecode: operand stack underflow"))
}

fn peek(stack: &[Value]) -> Result<&Value> {
    stack
        .last()
        .ok_or_else(|| Error::new("bytecode: operand stack underflow"))
}

fn name_of<'c>(chunk: &'c Chunk, idx: u32) -> Result<&'c str> {
    chunk
        .names
        .get(idx as usize)
        .map(|s| s.as_str())
        .ok_or_else(|| Error::new("bytecode: name index out of range"))
}

fn jump_to(chunk: &Chunk, target: u32) -> Result<usize> {
    let target = target as usize;
    if target > chunk.code.len() {
        return Err(Error::new("bytecode: jump past the end of the chunk"));
    }
    Ok(target)
}
