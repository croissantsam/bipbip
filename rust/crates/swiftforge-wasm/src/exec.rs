//! Instantiation and execution of a decoded module.
//!
//! Values live on the operand stack as their raw bits; the instruction decides
//! the type, so `i32` occupies the low 32 bits of one `u64` and an `f64` fills
//! it. Structured control flow is executed by walking the ranges the decoder
//! resolved: `Block`, `Loop` and `If` carry the index of their `end`, so a
//! branch unwinds by returning `Flow::Br(depth)` to the enclosing range and each
//! range decrements the depth. That keeps the interpreter free of a label stack.
//!
//! Validation is structural (indices, counts, section sizes, memory bounds);
//! the operand stack's types are not verified against the signature, which the
//! matrix in `docs/standards/js.md` says.

use super::decode::{DataSegment, Func, FuncType, ImportKind, Instr, Module, ValType};

macro_rules! cmp_i64 {
    ($stack:expr, $f:expr) => {{
        let b = pop($stack) as i64;
        let a = pop($stack) as i64;
        $stack.push($f(a, b) as u64);
    }};
}

macro_rules! bin_i64 {
    ($stack:expr, $f:expr) => {{
        let b = pop($stack) as i64;
        let a = pop($stack) as i64;
        $stack.push($f(a, b) as u64);
    }};
}
use swiftforge_js::{gc_function, Error, Function, NativeHost, Object, Result, Value};
use std::cell::RefCell;
use std::rc::Rc;

/// The page size of WebAssembly linear memory.
pub const PAGE: usize = 65_536;

/// One entry in the instance's function index space.
pub enum FuncEntry {
    /// Index into `module.funcs`.
    Defined(usize),
    /// A JS function imported by the module.
    Host(Value),
}

/// A running module: its functions, globals and linear memory.
pub struct Instance {
    pub module: Rc<Module>,
    pub funcs: Vec<FuncEntry>,
    /// The linear memory as the `ArrayBuffer` JS sees, so a `DataView` over it
    /// reads the bytes the module wrote.
    pub memory: Option<Value>,
    globals: RefCell<Vec<u64>>,
    memory_max: Option<u32>,
}

impl Instance {
    /// Instantiate a module against an import object.
    pub fn instantiate(it: &mut dyn NativeHost, module: Rc<Module>, imports: &Value) -> Result<Instance> {
        let mut funcs = Vec::with_capacity(module.func_count());
        for import in &module.imports {
            let ImportKind::Func(ty) = import.kind else {
                continue;
            };
            if ty as usize >= module.types.len() {
                return Err(Error::new("TypeError: an imported function names a missing type"));
            }
            let ns = it.get_member(imports, &import.module)?;
            let f = it.get_member(&ns, &import.name)?;
            if !matches!(f, Value::Function(_)) {
                return Err(Error::new(format!(
                    "TypeError: import {}.{} is not a function",
                    import.module, import.name
                )));
            }
            funcs.push(FuncEntry::Host(f));
        }
        for i in 0..module.funcs.len() {
            funcs.push(FuncEntry::Defined(i));
        }

        let memory = match &module.memory {
            Some((min, max)) => Some(new_array_buffer(*min as usize * PAGE)),
            None => match module.import_mem {
                Some(_) => {
                    // The memory import's own module and field names, not a
                    // guessed "env.memory": a module may name them anything.
                    let (module_name, field) = module
                        .imports
                        .iter()
                        .find_map(|i| match i.kind {
                            ImportKind::Memory { .. } => {
                                Some((i.module.clone(), i.name.clone()))
                            }
                            _ => None,
                        })
                        .ok_or_else(|| {
                            Error::new("LinkError: the module imports a memory it does not name")
                        })?;
                    let ns = it.get_member(imports, &module_name)?;
                    let mem = it.get_member(&ns, &field)?;
                    let buffer = match &mem {
                        Value::Object(o) if o.borrow().class == "WebAssembly.Memory" => {
                            it.get_member(&mem, "buffer")?
                        }
                        other => other.clone(),
                    };
                    let bytes = elements_len(&buffer);
                    let wanted = module.import_mem.unwrap().0 as usize * PAGE;
                    if bytes < wanted {
                        return Err(Error::new(
                            "LinkError: the imported memory is smaller than the module requires",
                        ));
                    }
                    Some(buffer)
                }
                None => None,
            },
        };

        let globals = module.globals.iter().map(|g| g.init).collect::<Vec<_>>();
        let instance = Instance {
            module: module.clone(),
            funcs,
            memory,
            globals: RefCell::new(globals),
            memory_max: module.memory.and_then(|(_, max)| max),
        };
        for segment in &module.data {
            instance.write_data(segment)?;
        }
        if let Some(start) = module.start {
            instance.call(it, start, &[])?;
        }
        Ok(instance)
    }

    fn write_data(&self, segment: &DataSegment) -> Result<()> {
        let Some(mem) = &self.memory else {
            return Err(Error::new(
                "LinkError: a data segment needs a memory the module does not have",
            ));
        };
        let Value::Object(o) = mem else {
            return Err(Error::new("LinkError: the memory is not a buffer"));
        };
        let mut o = o.borrow_mut();
        let start = segment.offset as usize;
        if start + segment.bytes.len() > o.elements.len() {
            return Err(Error::new(
                "LinkError: a data segment runs past the end of memory",
            ));
        }
        for (i, b) in segment.bytes.iter().enumerate() {
            o.elements[start + i] = Value::Number(*b as f64);
        }
        Ok(())
    }

    /// The current bits of global `idx`, for an exported global.
    pub fn global_value(&self, idx: u32) -> Option<u64> {
        self.globals.borrow().get(idx as usize).copied()
    }

    /// Call function `idx` with the given argument bits and return its result
    /// bits.
    pub fn call(&self, it: &mut dyn NativeHost, idx: u32, args: &[u64]) -> Result<Vec<u64>> {
        let ty = self
            .module
            .func_type(idx)
            .ok_or_else(|| Error::new("RuntimeError: call to a function that does not exist"))?
            .clone();
        if args.len() != ty.params.len() {
            return Err(Error::new(format!(
                "RuntimeError: expected {} arguments, got {}",
                ty.params.len(),
                args.len()
            )));
        }
        match self.funcs.get(idx as usize) {
            Some(FuncEntry::Host(f)) => {
                let f = f.clone();
                self.call_host(it, &f, &ty, args)
            }
            Some(FuncEntry::Defined(i)) => {
                let f = &self.module.funcs[*i];
                let mut locals = args.to_vec();
                locals.extend(f.locals.iter().map(|_| 0u64));
                let mut stack: Vec<u64> = Vec::with_capacity(16);
                match self.run(it, f, &mut locals, &mut stack, 0, f.body.len())? {
                    Some(Flow::Return) | None => {}
                    Some(Flow::Br(depth)) => {
                        return Err(Error::new(format!(
                            "RuntimeError: branch to a label {depth} deeper than the function"
                        )))
                    }
                }
                let n = ty.results.len();
                if stack.len() < n {
                    return Err(Error::new(
                        "RuntimeError: the function returned fewer values than its type",
                    ));
                }
                Ok(stack.split_off(stack.len() - n))
            }
            None => Err(Error::new("RuntimeError: call to a function that does not exist")),
        }
    }

    fn call_host(
        &self,
        it: &mut dyn NativeHost,
        f: &Value,
        ty: &FuncType,
        args: &[u64],
    ) -> Result<Vec<u64>> {
        let js_args: Vec<Value> = args
            .iter()
            .zip(&ty.params)
            .map(|(bits, ty)| match ty {
                ValType::I32 => Value::Number(*bits as u32 as i32 as f64),
                // The JS API hands an `i64` to a host function as a `BigInt`.
                ValType::I64 => super::bigint_value(*bits as i64),
                ValType::F32 => Value::Number(f32::from_bits(*bits as u32) as f64),
                ValType::F64 => Value::Number(f64::from_bits(*bits)),
            })
            .collect();
        let result = it.invoke(Value::Undefined, f.clone(), js_args)?;
        let mut out = Vec::with_capacity(ty.results.len());
        for (i, result_ty) in ty.results.iter().enumerate() {
            let v = match &result {
                // Several results are read from an array, in order; a single
                // one is the returned value itself.
                _ if ty.results.len() > 1 => match &result {
                    Value::Object(o) => o
                        .borrow()
                        .elements
                        .get(i)
                        .cloned()
                        .unwrap_or(Value::Undefined),
                    _ => Value::Undefined,
                },
                other => other.clone(),
            };
            out.push(match result_ty {
                ValType::I32 => v.to_number() as i64 as i32 as u32 as u64,
                // A host function answers an `i64` with a `BigInt`; a number is
                // the `TypeError` a browser raises.
                ValType::I64 => super::i64_bits(&v)?,
                ValType::F32 => (v.to_number() as f32).to_bits() as u64,
                ValType::F64 => v.to_number().to_bits(),
            });
        }
        Ok(out)
    }

    fn bytes(&self) -> Result<Rc<RefCell<Object>>> {
        match &self.memory {
            Some(Value::Object(o)) => Ok(o.clone()),
            _ => Err(Error::new(
                "RuntimeError: the module has no memory for this instruction",
            )),
        }
    }

    fn load(&self, addr: i32, n: usize) -> Result<u64> {
        let mem = self.bytes()?;
        let o = mem.borrow();
        let at = addr as u32 as usize;
        if at + n > o.elements.len() {
            return Err(Error::new(
                "RuntimeError: memory access out of bounds",
            ));
        }
        let mut raw = 0u64;
        for i in 0..n {
            raw |= ((o.elements[at + i].to_number() as u8) as u64) << (8 * i);
        }
        Ok(raw)
    }

    fn store(&self, addr: i32, n: usize, raw: u64) -> Result<()> {
        let mem = self.bytes()?;
        let mut o = mem.borrow_mut();
        let at = addr as u32 as usize;
        if at + n > o.elements.len() {
            return Err(Error::new(
                "RuntimeError: memory access out of bounds",
            ));
        }
        for i in 0..n {
            o.elements[at + i] = Value::Number(((raw >> (8 * i)) & 0xFF) as f64);
        }
        Ok(())
    }

    fn memory_pages(&self) -> Result<usize> {
        Ok(elements_len(&self.memory.clone().unwrap_or(Value::Undefined)) / PAGE)
    }

    fn grow_memory(&self, delta: u32) -> i32 {
        let Some(Value::Object(o)) = &self.memory else {
            return -1;
        };
        let mut o = o.borrow_mut();
        let pages = o.elements.len() / PAGE;
        let want = pages + delta as usize;
        if let Some(max) = self.memory_max {
            if want > max as usize {
                return -1;
            }
        }
        o.elements.resize(want * PAGE, Value::Number(0.0));
        o.set("byteLength", Value::Number((want * PAGE) as f64));
        pages as i32
    }

    /// Run instructions `from..to` of `f`.
    fn run(
        &self,
        it: &mut dyn NativeHost,
        f: &Func,
        locals: &mut Vec<u64>,
        stack: &mut Vec<u64>,
        from: usize,
        to: usize,
    ) -> Result<Option<Flow>> {
        let mut pc = from;
        while pc < to {
            match &f.body[pc] {
                Instr::Block { end } => {
                    match self.run(it, f, locals, stack, pc + 1, *end)? {
                        None | Some(Flow::Br(0)) => {}
                        Some(Flow::Br(n)) => return Ok(Some(Flow::Br(n - 1))),
                        Some(Flow::Return) => return Ok(Some(Flow::Return)),
                    }
                    pc = end + 1;
                    continue;
                }
                Instr::Loop { end } => {
                    loop {
                        let mut again = false;
                        match self.run(it, f, locals, stack, pc + 1, *end)? {
                            Some(Flow::Br(0)) => again = true,
                            Some(Flow::Br(n)) => return Ok(Some(Flow::Br(n - 1))),
                            Some(Flow::Return) => return Ok(Some(Flow::Return)),
                            None => {}
                        }
                        if !again {
                            break;
                        }
                    }
                    pc = end + 1;
                    continue;
                }
                Instr::If {
                    then_end,
                    end,
                    has_else,
                } => {
                    let cond = pop(stack) as u32;
                    let (a, b) = if cond != 0 {
                        (pc + 1, *then_end)
                    } else if *has_else {
                        (then_end + 1, *end)
                    } else {
                        (*end, *end)
                    };
                    match self.run(it, f, locals, stack, a, b)? {
                        None | Some(Flow::Br(0)) => {}
                        Some(Flow::Br(n)) => return Ok(Some(Flow::Br(n - 1))),
                        Some(Flow::Return) => return Ok(Some(Flow::Return)),
                    }
                    pc = end + 1;
                    continue;
                }
                Instr::Else { end } => {
                    // Only reached by falling into an else from the then arm,
                    // which the ranges above already exclude.
                    pc = end + 1;
                    continue;
                }
                Instr::End => {}
                Instr::Unreachable => {
                    return Err(Error::new("RuntimeError: unreachable executed"))
                }
                Instr::Nop => {}
                Instr::Br(depth) => return Ok(Some(Flow::Br(*depth))),
                Instr::BrIf(depth) => {
                    if pop(stack) != 0 {
                        return Ok(Some(Flow::Br(*depth)));
                    }
                }
                Instr::BrTable(targets, default) => {
                    let i = pop(stack) as u32 as usize;
                    let depth = targets.get(i).copied().unwrap_or(*default);
                    return Ok(Some(Flow::Br(depth)));
                }
                Instr::Return => return Ok(Some(Flow::Return)),
                Instr::Call(idx) => {
                    let ty = self
                        .module
                        .func_type(*idx)
                        .ok_or_else(|| Error::new("RuntimeError: call to a missing function"))?
                        .clone();
                    let n = ty.params.len();
                    if stack.len() < n {
                        return Err(Error::new("RuntimeError: the operand stack underflowed"));
                    }
                    let args = stack.split_off(stack.len() - n);
                    let results = self.call(it, *idx, &args)?;
                    stack.extend(results);
                }
                Instr::Drop => {
                    pop(stack);
                }
                Instr::Select => {
                    let cond = pop(stack) as u32;
                    let b = pop(stack);
                    let a = pop(stack);
                    stack.push(if cond != 0 { a } else { b });
                }
                Instr::LocalGet(i) => {
                    let v = *locals.get(*i as usize).ok_or_else(|| {
                        Error::new("RuntimeError: local index out of range")
                    })?;
                    stack.push(v);
                }
                Instr::LocalSet(i) => {
                    let v = pop(stack);
                    if let Some(l) = locals.get_mut(*i as usize) {
                        *l = v;
                    } else {
                        return Err(Error::new("RuntimeError: local index out of range"));
                    }
                }
                Instr::LocalTee(i) => {
                    let v = *stack
                        .last()
                        .ok_or_else(|| Error::new("RuntimeError: the operand stack underflowed"))?;
                    if let Some(l) = locals.get_mut(*i as usize) {
                        *l = v;
                    } else {
                        return Err(Error::new("RuntimeError: local index out of range"));
                    }
                }
                Instr::GlobalGet(i) => {
                    let g = self
                        .globals
                        .borrow()
                        .get(*i as usize)
                        .copied()
                        .ok_or_else(|| Error::new("RuntimeError: global index out of range"))?;
                    stack.push(g);
                }
                Instr::GlobalSet(i) => {
                    let v = pop(stack);
                    let mut g = self.globals.borrow_mut();
                    if let Some(slot) = g.get_mut(*i as usize) {
                        *slot = v;
                    } else {
                        return Err(Error::new("RuntimeError: global index out of range"));
                    }
                }
                Instr::I32Const(v) => stack.push(*v as u32 as u64),
                Instr::I64Const(v) => stack.push(*v as u64),
                Instr::F32Const(v) => stack.push(v.to_bits() as u64),
                Instr::F64Const(v) => stack.push(v.to_bits()),
                Instr::Num(op) => self.numeric(*op, stack)?,
                Instr::Load(op, offset) => {
                    let addr = pop(stack) as u32 as i32;
                    let raw = match op {
                        0x28 | 0x2A => self.load(addr.wrapping_add(*offset as i32), 4)?,
                        0x29 | 0x2B => self.load(addr.wrapping_add(*offset as i32), 8)?,
                        0x2C | 0x2D | 0x30 | 0x31 => {
                            self.load(addr.wrapping_add(*offset as i32), 1)?
                        }
                        0x2E | 0x2F | 0x32 | 0x33 => {
                            self.load(addr.wrapping_add(*offset as i32), 2)?
                        }
                        0x34 | 0x35 => self.load(addr.wrapping_add(*offset as i32), 4)?,
                        other => {
                            return Err(Error::new(format!(
                                "RuntimeError: load 0x{other:02X} is not implemented"
                            )))
                        }
                    };
                    // Sign-extend the narrow integer loads; float loads keep the
                    // bits they read.
                    let value = match op {
                        0x2C => raw as u8 as i8 as i32 as u32 as u64,
                        0x2E => raw as u16 as i16 as i32 as u32 as u64,
                        0x30 => raw as u8 as i8 as i64 as u64,
                        0x32 => raw as u16 as i16 as i64 as u64,
                        _ => raw,
                    };
                    stack.push(value);
                }
                Instr::Store(op, offset) => {
                    let raw = pop(stack);
                    let addr = pop(stack) as u32 as i32;
                    let n = match op {
                        0x36 | 0x38 | 0x3A | 0x3B => 4,
                        0x37 | 0x39 | 0x3C | 0x3D => 8,
                        0x3E => 2,
                        other => {
                            return Err(Error::new(format!(
                                "RuntimeError: store 0x{other:02X} is not implemented"
                            )))
                        }
                    };
                    self.store(addr.wrapping_add(*offset as i32), n, raw)?;
                }
                Instr::MemorySize => {
                    let pages = self.memory_pages()?;
                    stack.push(pages as u64);
                }
                Instr::MemoryGrow => {
                    let delta = pop(stack) as u32;
                    let old = self.grow_memory(delta);
                    stack.push(old as i32 as u32 as u64);
                }
            }
            pc += 1;
        }
        Ok(None)
    }

    /// A numeric instruction, keyed by its opcode byte.
    fn numeric(&self, op: u8, stack: &mut Vec<u64>) -> Result<()> {
        macro_rules! bin_i32 {
            ($f:expr) => {{
                let b = pop(stack) as u32 as i32;
                let a = pop(stack) as u32 as i32;
                stack.push($f(a, b) as u32 as u64);
            }};
        }
        macro_rules! cmp_i32 {
            ($f:expr) => {{
                let b = pop(stack) as u32 as i32;
                let a = pop(stack) as u32 as i32;
                stack.push($f(a, b) as u64);
            }};
        }
        match op {
            // i32 comparisons
            0x45 => {
                let a = pop(stack) as u32 as i32;
                stack.push((a == 0) as u64)
            }
            0x46 => cmp_i32!(|a, b| (a == b) as u32),
            0x47 => cmp_i32!(|a, b| (a != b) as u32),
            0x48 => cmp_i32!(|a, b| (a < b) as u32),
            0x49 => cmp_i32!(|a: i32, b: i32| ((a as u32) < (b as u32)) as u32),
            0x4A => cmp_i32!(|a, b| (a > b) as u32),
            0x4B => cmp_i32!(|a: i32, b: i32| ((a as u32) > (b as u32)) as u32),
            0x4C => cmp_i32!(|a, b| (a <= b) as u32),
            0x4D => cmp_i32!(|a: i32, b: i32| ((a as u32) <= (b as u32)) as u32),
            0x4E => cmp_i32!(|a, b| (a >= b) as u32),
            0x4F => cmp_i32!(|a: i32, b: i32| ((a as u32) >= (b as u32)) as u32),
            // i32 arithmetic
            0x67 => {
                let a = pop(stack) as u32;
                stack.push(a.leading_zeros() as u64)
            }
            0x68 => {
                let a = pop(stack) as u32;
                stack.push(a.trailing_zeros() as u64)
            }
            0x69 => {
                let a = pop(stack) as u32;
                stack.push(a.count_ones() as u64)
            }
            0x6A => bin_i32!(|a: i32, b: i32| a.wrapping_add(b)),
            0x6B => bin_i32!(|a: i32, b: i32| a.wrapping_sub(b)),
            0x6C => bin_i32!(|a: i32, b: i32| a.wrapping_mul(b)),
            0x6D => {
                let b = pop(stack) as u32 as i32;
                let a = pop(stack) as u32 as i32;
                if b == 0 || (a == i32::MIN && b == -1) {
                    return Err(Error::new("RuntimeError: integer divide by zero or overflow"));
                }
                stack.push((a / b) as u32 as u64);
            }
            0x6E => {
                let b = pop(stack) as u32;
                let a = pop(stack) as u32;
                if b == 0 {
                    return Err(Error::new("RuntimeError: integer divide by zero"));
                }
                stack.push((a / b) as u64);
            }
            0x6F => {
                let b = pop(stack) as u32 as i32;
                let a = pop(stack) as u32 as i32;
                if b == 0 {
                    return Err(Error::new("RuntimeError: integer divide by zero"));
                }
                stack.push(a.wrapping_rem(b) as u32 as u64);
            }
            0x70 => {
                let b = pop(stack) as u32;
                let a = pop(stack) as u32;
                if b == 0 {
                    return Err(Error::new("RuntimeError: integer divide by zero"));
                }
                stack.push((a % b) as u64);
            }
            0x71 => bin_i32!(|a, b| a & b),
            0x72 => bin_i32!(|a, b| a | b),
            0x73 => bin_i32!(|a, b| a ^ b),
            0x74 => bin_i32!(|a: i32, b: i32| a.wrapping_shl(b as u32)),
            0x75 => bin_i32!(|a: i32, b: i32| a.wrapping_shr(b as u32)),
            0x76 => bin_i32!(|a: i32, b: i32| ((a as u32).wrapping_shr(b as u32)) as i32),
            0x77 => bin_i32!(|a: i32, b: i32| a.rotate_left(b as u32 & 31)),
            0x78 => bin_i32!(|a: i32, b: i32| a.rotate_right(b as u32 & 31)),
            // i64 comparisons
            0x50 => {
                let a = pop(stack) as i64;
                stack.push((a == 0) as u64)
            }
            0x51 => cmp_i64!(stack, |a: i64, b: i64| (a == b) as u32),
            0x52 => cmp_i64!(stack, |a: i64, b: i64| (a != b) as u32),
            0x53 => cmp_i64!(stack, |a: i64, b: i64| (a < b) as u32),
            0x54 => cmp_i64!(stack, |a: i64, b: i64| ((a as u64) < (b as u64)) as u32),
            0x55 => cmp_i64!(stack, |a: i64, b: i64| (a > b) as u32),
            0x56 => cmp_i64!(stack, |a: i64, b: i64| ((a as u64) > (b as u64)) as u32),
            0x57 => cmp_i64!(stack, |a: i64, b: i64| (a <= b) as u32),
            0x58 => cmp_i64!(stack, |a: i64, b: i64| ((a as u64) <= (b as u64)) as u32),
            0x59 => cmp_i64!(stack, |a: i64, b: i64| (a >= b) as u32),
            0x5A => cmp_i64!(stack, |a: i64, b: i64| ((a as u64) >= (b as u64)) as u32),
            // i64 arithmetic
            0x7C => bin_i64!(stack, |a: i64, b: i64| a.wrapping_add(b)),
            0x7D => bin_i64!(stack, |a: i64, b: i64| a.wrapping_sub(b)),
            0x7E => bin_i64!(stack, |a: i64, b: i64| a.wrapping_mul(b)),
            0x7F => {
                let b = pop(stack) as i64;
                let a = pop(stack) as i64;
                if b == 0 || (a == i64::MIN && b == -1) {
                    return Err(Error::new("RuntimeError: integer divide by zero or overflow"));
                }
                stack.push((a / b) as u64);
            }
            0x80 => {
                let b = pop(stack) as u64;
                let a = pop(stack) as u64;
                if b == 0 {
                    return Err(Error::new("RuntimeError: integer divide by zero"));
                }
                stack.push(a / b);
            }
            0x81 => {
                let b = pop(stack) as i64;
                let a = pop(stack) as i64;
                if b == 0 {
                    return Err(Error::new("RuntimeError: integer divide by zero"));
                }
                stack.push(a.wrapping_rem(b) as u64);
            }
            0x82 => {
                let b = pop(stack) as u64;
                let a = pop(stack) as u64;
                if b == 0 {
                    return Err(Error::new("RuntimeError: integer divide by zero"));
                }
                stack.push(a % b);
            }
            0x83 => bin_i64!(stack, |a: i64, b: i64| a & b),
            0x84 => bin_i64!(stack, |a: i64, b: i64| a | b),
            0x85 => bin_i64!(stack, |a: i64, b: i64| a ^ b),
            0x86 => bin_i64!(stack, |a: i64, b: i64| a.wrapping_shl(b as u32)),
            0x87 => bin_i64!(stack, |a: i64, b: i64| a.wrapping_shr(b as u32)),
            0x88 => bin_i64!(stack, |a: i64, b: i64| ((a as u64).wrapping_shr(b as u32)) as i64),
            // float comparisons and arithmetic
            0x5B..=0x60 => {
                let b = pop_f32(stack);
                let a = pop_f32(stack);
                let r = match op {
                    0x5B => a == b,
                    0x5C => a != b,
                    0x5D => a < b,
                    0x5E => a > b,
                    0x5F => a <= b,
                    0x60 => a >= b,
                    _ => unreachable!(),
                };
                stack.push(r as u64);
            }
            0x61..=0x66 => {
                let b = pop_f64(stack);
                let a = pop_f64(stack);
                let r = match op {
                    0x61 => a == b,
                    0x62 => a != b,
                    0x63 => a < b,
                    0x64 => a > b,
                    0x65 => a <= b,
                    0x66 => a >= b,
                    _ => unreachable!(),
                };
                stack.push(r as u64);
            }
            0x8B..=0x91 => {
                let a = pop_f32(stack);
                let r = match op {
                    0x8B => a.abs(),
                    0x8C => -a,
                    0x8D => a.ceil(),
                    0x8E => a.floor(),
                    0x8F => a.trunc(),
                    0x90 => wasm_nearest(a as f64) as f32,
                    0x91 => a.sqrt(),
                    _ => unreachable!(),
                };
                stack.push(r.to_bits() as u64);
            }
            0x92..=0x98 => {
                let b = pop_f32(stack);
                let a = pop_f32(stack);
                let r = match op {
                    0x92 => a + b,
                    0x93 => a - b,
                    0x94 => a * b,
                    0x95 => a / b,
                    0x96 => wasm_min(a as f64, b as f64) as f32,
                    0x97 => wasm_max(a as f64, b as f64) as f32,
                    0x98 => a.copysign(b),
                    _ => unreachable!(),
                };
                stack.push(r.to_bits() as u64);
            }
            0x99..=0x9F => {
                let a = pop_f64(stack);
                let r = match op {
                    0x99 => a.abs(),
                    0x9A => -a,
                    0x9B => a.ceil(),
                    0x9C => a.floor(),
                    0x9D => a.trunc(),
                    0x9E => wasm_nearest(a),
                    0x9F => a.sqrt(),
                    _ => unreachable!(),
                };
                stack.push(r.to_bits());
            }
            0xA0..=0xA6 => {
                let b = pop_f64(stack);
                let a = pop_f64(stack);
                let r = match op {
                    0xA0 => a + b,
                    0xA1 => a - b,
                    0xA2 => a * b,
                    0xA3 => a / b,
                    0xA4 => wasm_min(a, b),
                    0xA5 => wasm_max(a, b),
                    0xA6 => a.copysign(b),
                    _ => unreachable!(),
                };
                stack.push(r.to_bits());
            }
            // conversions
            0xA7 => {
                let a = pop(stack) as u32;
                stack.push(a as u64)
            }
            0xA8 => {
                let v = pop_f32(stack) as f64;
                stack.push(trunc_to_i32(v)? as u32 as u64)
            }
            0xA9 => {
                let v = pop_f32(stack) as f64;
                stack.push(trunc_to_u32(v)? as u64)
            }
            0xAA => {
                let v = pop_f64(stack);
                stack.push(trunc_to_i32(v)? as u32 as u64)
            }
            0xAB => {
                let v = pop_f64(stack);
                stack.push(trunc_to_u32(v)? as u64)
            }
            0xAC => {
                let a = pop(stack) as u32 as i32 as i64;
                stack.push(a as u64)
            }
            0xAD => {
                let a = pop(stack) as u32;
                stack.push(a as u64)
            }
            0xAE => {
                let v = pop_f32(stack) as f64;
                stack.push(trunc_to_i64(v)? as u64)
            }
            0xAF => {
                let v = pop_f32(stack) as f64;
                stack.push(trunc_to_u64(v)?)
            }
            0xB0 => {
                let v = pop_f64(stack);
                stack.push(trunc_to_i64(v)? as u64)
            }
            0xB1 => {
                let v = pop_f64(stack);
                stack.push(trunc_to_u64(v)?)
            }
            0xB2 => {
                let a = pop(stack) as u32 as i32;
                stack.push((a as f32).to_bits() as u64)
            }
            0xB3 => {
                let a = pop(stack) as u32;
                stack.push((a as f32).to_bits() as u64)
            }
            0xB4 => {
                let a = pop(stack) as u64 as i64;
                stack.push((a as f32).to_bits() as u64)
            }
            0xB5 => {
                let a = pop(stack) as u64;
                stack.push((a as f32).to_bits() as u64)
            }
            0xB6 => {
                let a = pop_f64(stack);
                stack.push((a as f32).to_bits() as u64)
            }
            0xB7 => {
                let a = pop(stack) as u32 as i32;
                stack.push((a as f64).to_bits())
            }
            0xB8 => {
                let a = pop(stack) as u32;
                stack.push((a as f64).to_bits())
            }
            0xB9 => {
                let a = pop(stack) as i64;
                stack.push((a as f64).to_bits())
            }
            0xBA => {
                let a = pop(stack);
                stack.push((a as f64).to_bits())
            }
            0xBB => {
                let a = pop_f32(stack);
                stack.push((a as f64).to_bits())
            }
            0xBC => {
                let a = pop(stack);
                stack.push(a as u32 as u64)
            }
            0xBD => {
                let a = pop(stack);
                stack.push(a)
            }
            0xBE => {
                let a = pop_f32(stack);
                stack.push(a.to_bits() as u64)
            }
            0xBF => {
                let a = pop_f64(stack);
                stack.push(a.to_bits())
            }
            0xC0 => {
                let a = pop(stack);
                stack.push((a as u32 as i32 as i8 as i32) as u32 as u64)
            }
            0xC1 => {
                let a = pop(stack);
                stack.push((a as u32 as i32 as i16 as i32) as u32 as u64)
            }
            other => return Err(unimplemented(other)),
        }
        Ok(())
    }
}

/// Where a branch goes when the range around it unwinds.
enum Flow {
    Br(u32),
    Return,
}

fn unimplemented(op: u8) -> Error {
    Error::new(format!(
        "RuntimeError: wasm instruction 0x{op:02X} is not implemented"
    ))
}

fn pop(stack: &mut Vec<u64>) -> u64 {
    stack.pop().unwrap_or(0)
}

fn pop_f32(stack: &mut Vec<u64>) -> f32 {
    f32::from_bits(pop(stack) as u32)
}

fn pop_f64(stack: &mut Vec<u64>) -> f64 {
    f64::from_bits(pop(stack))
}

/// `f32.min`/`f32.max`: a NaN operand propagates, and -0 is below +0.
fn wasm_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a == 0.0 && b == 0.0 {
        return if a.is_sign_negative() { a } else { b };
    }
    a.min(b)
}

fn wasm_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a == 0.0 && b == 0.0 {
        return if a.is_sign_negative() { b } else { a };
    }
    a.max(b)
}

/// `f32.nearest`/`f64.nearest`: round to the nearest integer, ties to even,
/// keeping the sign of a zero result.
fn wasm_nearest(a: f64) -> f64 {
    if !a.is_finite() {
        return a;
    }
    let r = a.round_ties_even();
    if r == 0.0 && a.is_sign_negative() {
        -0.0
    } else {
        r
    }
}

/// A float-to-int conversion, trapping on NaN and on a value outside the
/// destination range (the wasm rule; a JS `|0` would wrap instead).
fn checked_trunc(v: f64, lo: f64, hi: f64) -> Result<f64> {
    if v.is_nan() {
        return Err(Error::new("RuntimeError: invalid conversion to integer"));
    }
    let t = v.trunc();
    if t < lo || t > hi {
        return Err(Error::new("RuntimeError: integer overflow"));
    }
    Ok(t)
}

fn trunc_to_i32(v: f64) -> Result<i32> {
    Ok(checked_trunc(v, i32::MIN as f64, i32::MAX as f64)? as i32)
}

fn trunc_to_u32(v: f64) -> Result<u32> {
    Ok(checked_trunc(v, 0.0, u32::MAX as f64)? as u32)
}

fn trunc_to_i64(v: f64) -> Result<i64> {
    Ok(checked_trunc(v, i64::MIN as f64, i64::MAX as f64)? as i64)
}

fn trunc_to_u64(v: f64) -> Result<u64> {
    Ok(checked_trunc(v, 0.0, u64::MAX as f64)? as u64)
}

/// An `ArrayBuffer` with `len` zero bytes, as the memory a JS `DataView` reads.
pub fn new_array_buffer(len: usize) -> Value {
    let buf = Value::array((0..len).map(|_| Value::Number(0.0)).collect());
    let mut o = buf.as_object().borrow_mut();
    o.class = "ArrayBuffer".to_string();
    o.is_array = false;
    o.set("byteLength", Value::Number(len as f64));
    drop(o);
    buf
}

/// The byte length of a buffer, or 0 for a value that is not one.
pub fn elements_len(v: &Value) -> usize {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            match o.get("byteLength") {
                Some(Value::Number(n)) => *n as usize,
                _ => o.elements.len(),
            }
        }
        _ => 0,
    }
}

/// Mark a function as native so a module export can be built from it.
pub(crate) fn native(f: impl Fn(&mut dyn NativeHost, Value, Vec<Value>) -> Result<Value> + 'static) -> Value {
    Value::Function(gc_function(Function::Native(Box::new(f))))
}
