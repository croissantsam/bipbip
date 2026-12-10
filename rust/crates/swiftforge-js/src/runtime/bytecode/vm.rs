//! The executor: explicit call frames over one operand stack, one loop for all
//! of them.
//!
//! A `Frame` holds the chunk it runs, its instruction pointer, the base of its
//! locals in the shared slot stack, its `this` and the environment it was built
//! in. A call to a compiled function (ADR 0050 step 1) pushes a frame and the
//! loop continues in the callee; `Return` pops it and leaves the value on the
//! caller's operand stack. A call to anything else goes through
//! `Interpreter::call`, so host functions and tree-walked functions keep exactly
//! the semantics they had.
//!
//! Every operator goes through the tree walker's own helper, so agreement is by
//! construction and only the control flow is new. Errors are ordinary
//! `Error`s: a `ReferenceError` from a missing global carries the same offset
//! the walker reports, because both ask `eval_ident`.

use std::rc::Rc;

use crate::ast::{BinaryOp, UnaryOp};
use crate::error::{Error, Result};
use crate::runtime::objects::unboxed;
use crate::runtime::{Env, Interpreter};
use crate::value::{apply_unary, to_property_key, Function, Value};

use super::{Chunk, Instr};

/// One activation: the code it runs, its position in it, where its locals start
/// in the shared slot stack, its `this`, and the environment it closed over.
struct Frame {
    code: Rc<Chunk>,
    pc: usize,
    base: usize,
    this: Value,
    closure: Env,
}

impl<'a> Interpreter<'a> {
    /// Run a compiled chunk in the global scope, answering the program's
    /// completion value: the value of its last expression statement.
    pub fn run_bytecode(&mut self, chunk: &Rc<Chunk>) -> Result<Value> {
        let env = self.global.clone();
        self.hoist_chunk(chunk, &env);
        let mut slots = vec![Value::Undefined; chunk.slots.max(1)];
        let this = self.this.clone().unwrap_or(Value::Undefined);
        let value = self.exec_chunk(chunk.clone(), &mut slots, 0, false, this, env)?;
        self.drain_microtasks()?;
        self.gc_safepoint();
        Ok(value)
    }

    /// The path `run` takes for a program the compiler accepts: the chunk, then
    /// the same completion rule the tree walker applies — one drain, then a
    /// trailing *pure* identifier or member chain is re-read so `run` sees
    /// post-microtask state (`exec.rs::run_body`).
    ///
    /// The re-read re-runs the trailing expression's own instructions, in the
    /// same slots, instead of asking the walker: a binding may live in a slot
    /// no environment holds, and the range is side-effect-free by construction
    /// (`pure_read` refuses calls, `new`, assignments and updates).
    pub(crate) fn run_chunk(&mut self, chunk: &Rc<Chunk>) -> Result<Value> {
        self.profile.vm_runs += 1;
        let env = self.global.clone();
        self.hoist_chunk(chunk, &env);
        let mut slots = vec![Value::Undefined; chunk.slots.max(1)];
        let this = self.this.clone().unwrap_or(Value::Undefined);
        let code = chunk.clone();
        let mut value = self.exec_chunk(code.clone(), &mut slots, 0, false, this, env.clone())?;
        self.drain_microtasks()?;
        if let Some(start) = chunk.trailing_read {
            let this = self.this.clone().unwrap_or(Value::Undefined);
            value = self.exec_chunk(
                code,
                &mut slots,
                start as usize,
                true,
                this,
                env,
            )?;
        }
        self.gc_safepoint();
        Ok(value)
    }

    /// Call a compiled function from the tree walker: one activation, in its
    /// own slots. The caller has already applied the `this` rule it wants.
    pub(crate) fn invoke_bytecode(
        &mut self,
        chunk: Rc<Chunk>,
        closure: Env,
        this: Value,
        args: Vec<Value>,
    ) -> Result<Value> {
        let params = chunk.params as usize;
        let mut slots = vec![Value::Undefined; chunk.slots.max(1)];
        for (i, arg) in args.into_iter().take(params).enumerate() {
            slots[i] = arg;
        }
        self.exec_chunk(chunk, &mut slots, 0, false, this, closure)
    }

    /// The walker's own hoist instantiates each top-level declaration in the
    /// global scope before the first statement runs, so a call above the
    /// declaration sees the same function object, and a `var x;` with no
    /// initializer keeps the value an earlier assignment gave it. This is the
    /// same call `run_in` makes for a tree-walked program.
    fn hoist_chunk(&mut self, chunk: &Chunk, env: &Env) {
        for decl in &chunk.hoist {
            self.hoist_stmt(decl, env);
        }
    }

    /// Push the frame of a compiled callee. The parameters take the leading
    /// slots, the rest start `undefined`; a sloppy function called without a
    /// receiver gets the global object, as in the walker.
    fn push_call_frame(
        &mut self,
        frames: &mut Vec<Frame>,
        slots: &mut Vec<Value>,
        f: &Rc<Function>,
        this: Value,
        args: Vec<Value>,
    ) -> Result<()> {
        // `call_with_this` counts a call before it dispatches; a frame push is
        // the same event, and the profiler must count it once.
        self.profile.calls += 1;
        self.profile.vm_frames += 1;
        let Function::Bytecode {
            chunk,
            closure,
            params,
            strict,
            ..
        } = f.as_ref()
        else {
            return Err(Error::new("bytecode: call frame for a non-bytecode function"));
        };
        if frames.len() >= crate::runtime::MAX_DEPTH {
            return Err(Error::new("RangeError: call stack exceeded"));
        }
        let this = if matches!(this, Value::Undefined | Value::Null) && !*strict {
            self.global_this_value()
        } else {
            this
        };
        let base = slots.len();
        slots.resize(base + chunk.slots.max(1), Value::Undefined);
        for (i, arg) in args.into_iter().take(*params as usize).enumerate() {
            slots[base + i] = arg;
        }
        frames.push(Frame {
            code: chunk.clone(),
            pc: 0,
            base,
            this,
            closure: closure.clone(),
        });
        Ok(())
    }

    /// The instruction loop. `stop_at_last` ends the run at the next
    /// `StoreLast`, which is how the trailing re-read starts and finishes on
    /// one expression.
    fn exec_chunk(
        &mut self,
        code: Rc<Chunk>,
        slots: &mut Vec<Value>,
        start: usize,
        stop_at_last: bool,
        this: Value,
        closure: Env,
    ) -> Result<Value> {
        let mut stack: Vec<Value> = Vec::with_capacity(16);
        let mut frames: Vec<Frame> = vec![Frame {
            code,
            pc: start,
            base: 0,
            this,
            closure,
        }];
        let mut last = Value::Undefined;
        loop {
            // Same watchdog granularity as the walker, which ticks per node.
            self.tick()?;
            // The walker's `evals` counts expression nodes it evaluated. Here
            // the unit is an instruction: one node's work, in a form this loop
            // can count without walking it again.
            self.profile.evals += 1;
            let top = frames.len() - 1;
            let (instr, base) = {
                let frame = &mut frames[top];
                let Some(instr) = frame.code.code.get(frame.pc).copied() else {
                    break;
                };
                frame.pc += 1;
                (instr, frame.base)
            };
            match instr {
                Instr::Const(idx) => {
                    let v = frames[top]
                        .code
                        .constants
                        .get(idx as usize)
                        .cloned()
                        .ok_or_else(|| Error::new("bytecode: constant index out of range"))?;
                    stack.push(v);
                }
                Instr::Undefined => stack.push(Value::Undefined),
                Instr::LoadSlot(slot) => {
                    let v = slot_value(slots, base, slot)?;
                    stack.push(v);
                }
                Instr::StoreSlot(slot) => {
                    let v = pop(&mut stack)?;
                    let cell = slot_mut(slots, base, slot)?;
                    *cell = v;
                }
                Instr::LoadGlobal { name, offset } => {
                    let name = name_of(&frames[top].code, name)?;
                    let v = self.eval_ident(name, offset as usize, &frames[top].closure)?;
                    stack.push(v);
                }
                Instr::StoreGlobal { name, .. } => {
                    let v = pop(&mut stack)?;
                    let name = name_of(&frames[top].code, name)?;
                    let mut scope = frames[top].closure.borrow_mut();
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
                    if stop_at_last {
                        break;
                    }
                }
                Instr::Jump(target) => {
                    let target = jump_to(&frames[top].code, target)?;
                    set_pc(&mut frames, target)?;
                }
                Instr::JumpIfFalse(target) => {
                    let v = pop(&mut stack)?;
                    if !v.is_truthy() {
                        let target = jump_to(&frames[top].code, target)?;
                    set_pc(&mut frames, target)?;
                    }
                }
                Instr::JumpIfTruthyPop(target) => {
                    let v = pop(&mut stack)?;
                    if v.is_truthy() {
                        let target = jump_to(&frames[top].code, target)?;
                    set_pc(&mut frames, target)?;
                    }
                }
                Instr::JumpIfFalsyKeep(target) => {
                    let v = peek(&stack)?;
                    if !v.is_truthy() {
                        let target = jump_to(&frames[top].code, target)?;
                    set_pc(&mut frames, target)?;
                    }
                }
                Instr::JumpIfTruthyKeep(target) => {
                    let v = peek(&stack)?;
                    if v.is_truthy() {
                        let target = jump_to(&frames[top].code, target)?;
                    set_pc(&mut frames, target)?;
                    }
                }
                Instr::JumpIfNotNullishKeep(target) => {
                    let v = peek(&stack)?;
                    if !matches!(v, Value::Null | Value::Undefined) {
                        let target = jump_to(&frames[top].code, target)?;
                    set_pc(&mut frames, target)?;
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
                    match &callee {
                        Value::Function(f) if matches!(f.as_ref(), Function::Bytecode { .. }) => {
                            self.push_call_frame(
                                &mut frames,
                                slots,
                                f,
                                Value::Undefined,
                                args,
                            )?;
                        }
                        _ => {
                            let v = self.call(callee, args)?;
                            stack.push(v);
                        }
                    }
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
                    // as `this`.
                    match self.ctx.call_method(&receiver, &key, args.clone()) {
                        Some(result) => stack.push(result?),
                        None => {
                            let f = self.get_member(&receiver, &key)?;
                            match &f {
                                Value::Function(fun)
                                    if matches!(fun.as_ref(), Function::Bytecode { .. }) =>
                                {
                                    self.push_call_frame(
                                        &mut frames,
                                        slots,
                                        fun,
                                        receiver,
                                        args,
                                    )?;
                                }
                                _ => {
                                    let v = self.call_with_this(receiver, f, args)?;
                                    stack.push(v);
                                }
                            }
                        }
                    }
                }
                Instr::MakeFunction(idx) => {
                    let (sub, closure) = {
                        let frame = &frames[top];
                        let sub = frame
                            .code
                            .functions
                            .get(idx as usize)
                            .cloned()
                            .ok_or_else(|| {
                                Error::new("bytecode: function index out of range")
                            })?;
                        (sub, frame.closure.clone())
                    };
                    let name = sub.name.clone();
                    let params = sub.params;
                    let strict = sub.strict;
                    let f = crate::runtime::gc::function(Function::Bytecode {
                        chunk: sub,
                        closure,
                        name,
                        params,
                        strict,
                    });
                    stack.push(Value::Function(f));
                }
                Instr::This => {
                    let this = frames[top].this.clone();
                    stack.push(this);
                }
                Instr::Return => {
                    let v = pop(&mut stack)?;
                    frames.pop();
                    if frames.is_empty() {
                        last = v;
                        break;
                    }
                    stack.push(v);
                }
                Instr::Halt => {
                    frames.pop();
                    if frames.is_empty() {
                        break;
                    }
                }
            }
        }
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

/// Move the innermost frame's instruction pointer, refusing a target outside
/// its chunk.
fn set_pc(frames: &mut [Frame], target: usize) -> Result<()> {
    let frame = frames
        .last_mut()
        .ok_or_else(|| Error::new("bytecode: no frame to jump in"))?;
    frame.pc = target;
    Ok(())
}

fn slot_value(slots: &[Value], base: usize, slot: u16) -> Result<Value> {
    slots
        .get(base + slot as usize)
        .cloned()
        .ok_or_else(|| Error::new("bytecode: slot out of range"))
}

fn slot_mut(slots: &mut [Value], base: usize, slot: u16) -> Result<&mut Value> {
    let at = base + slot as usize;
    slots
        .get_mut(at)
        .ok_or_else(|| Error::new("bytecode: slot out of range"))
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
