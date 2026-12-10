//! Decoding of the WebAssembly core binary format: the section walk, the type
//! list, the function bodies and their instruction stream.
//!
//! A body is decoded into a flat `Vec<Instr>` with `block`/`loop`/`if` carrying
//! the index of their matching `end` (and `else`), so the interpreter never
//! re-scans the bytes and the nesting is confirmed at load time. Anything this
//! decoder does not read is a named error, never a guess: a module that uses a
//! table, an element segment or an opcode outside the implemented set fails to
//! decode with the reason. See `docs/standards/js.md` for the matrix row.

/// A WebAssembly value type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
}

impl ValType {
    fn from_byte(b: u8) -> Result<ValType, String> {
        match b {
            0x7F => Ok(ValType::I32),
            0x7E => Ok(ValType::I64),
            0x7D => Ok(ValType::F32),
            0x7C => Ok(ValType::F64),
            other => Err(format!("value type 0x{other:02X} is not supported")),
        }
    }
}

/// A function signature.
#[derive(Clone, Debug)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

/// An import.
pub struct Import {
    pub module: String,
    pub name: String,
    pub kind: ImportKind,
}

pub enum ImportKind {
    Func(u32),
    Memory { min: u32, max: Option<u32> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Func,
    Memory,
    Global,
}

pub struct Export {
    pub name: String,
    pub kind: ExportKind,
    pub index: u32,
}

pub struct GlobalDef {
    pub ty: ValType,
    pub mutable: bool,
    /// The initial value's bits (an `i32.const` init expression).
    pub init: u64,
}

/// A defined function: its signature and its decoded body.
pub struct Func {
    pub ty: u32,
    /// Locals after the parameters, as `locals.len()` entries of one type
    /// (declared as `(count, type)` runs in the binary).
    pub locals: Vec<ValType>,
    pub body: Vec<Instr>,
}

/// An active data segment: `offset` bytes into memory 0.
pub struct DataSegment {
    pub offset: u32,
    pub bytes: Vec<u8>,
}

/// A decoded module.
pub struct Module {
    pub types: Vec<FuncType>,
    pub imports: Vec<Import>,
    /// Type index of each imported function, in import order.
    pub import_funcs: Vec<u32>,
    /// The imported memory's limits, if the module imports one.
    pub import_mem: Option<(u32, Option<u32>)>,
    /// The module's own memory's limits, if it defines one.
    pub memory: Option<(u32, Option<u32>)>,
    pub funcs: Vec<Func>,
    pub globals: Vec<GlobalDef>,
    pub exports: Vec<Export>,
    pub start: Option<u32>,
    pub data: Vec<DataSegment>,
}

impl Module {
    /// The signature of function `idx`, imports first.
    pub fn func_type(&self, idx: u32) -> Option<&FuncType> {
        let idx = idx as usize;
        let ty = if idx < self.import_funcs.len() {
            self.import_funcs[idx]
        } else {
            self.funcs.get(idx - self.import_funcs.len())?.ty
        };
        self.types.get(ty as usize)
    }

    /// The number of functions (imported and defined) in the module's index
    /// space.
    pub fn func_count(&self) -> usize {
        self.import_funcs.len() + self.funcs.len()
    }
}

/// One decoded instruction.
pub enum Instr {
    Unreachable,
    Nop,
    /// `block`: `end` is the index of the matching `End`.
    Block { end: usize },
    /// `loop`: `end` is the index of the matching `End`; `br 0` restarts the
    /// body.
    Loop { end: usize },
    /// `if`: `then_end` is the `Else` marker or the `End`; `end` is the `End`.
    If { then_end: usize, end: usize, has_else: bool },
    Else { end: usize },
    End,
    Br(u32),
    BrIf(u32),
    BrTable(Vec<u32>, u32),
    Return,
    Call(u32),
    Drop,
    Select,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    I32Const(i32),
    I64Const(i64),
    F32Const(f32),
    F64Const(f64),
    /// A numeric instruction with no immediate, kept as its opcode byte and
    /// interpreted by `exec` (see `docs/standards/js.md` for the set).
    Num(u8),
    /// A memory access: opcode byte plus the static byte offset.
    Load(u8, u32),
    Store(u8, u32),
    MemorySize,
    MemoryGrow,
}

struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Cur<'a> {
    fn byte(&mut self) -> Result<u8, String> {
        let b = *self
            .b
            .get(self.p)
            .ok_or_else(|| "unexpected end of a wasm section".to_string())?;
        self.p += 1;
        Ok(b)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.p + n > self.b.len() {
            return Err("unexpected end of a wasm section".to_string());
        }
        let s = &self.b[self.p..self.p + n];
        self.p += n;
        Ok(s)
    }

    /// Unsigned LEB128, at most 32 significant bits.
    fn u32(&mut self) -> Result<u32, String> {
        let mut result: u32 = 0;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift < 32 {
                result |= ((b & 0x7F) as u32) << shift;
            }
            if b & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
            if shift >= 35 {
                return Err("a LEB128 integer is too long".to_string());
            }
        }
    }

    /// Signed LEB128, at most 32 significant bits.
    fn i32(&mut self) -> Result<i32, String> {
        let mut result: i64 = 0;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            result |= ((b & 0x7F) as i64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && (b & 0x40) != 0 {
                    result |= -1 << shift;
                }
                return Ok(result as i32);
            }
            if shift >= 35 {
                return Err("a LEB128 integer is too long".to_string());
            }
        }
    }

    /// Signed LEB128, at most 64 significant bits.
    fn i64(&mut self) -> Result<i64, String> {
        let mut result: i64 = 0;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift < 64 {
                result |= ((b & 0x7F) as i64) << shift;
            }
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && (b & 0x40) != 0 {
                    result |= -1 << shift;
                }
                return Ok(result);
            }
            if shift >= 70 {
                return Err("a LEB128 integer is too long".to_string());
            }
        }
    }

    fn f32(&mut self) -> Result<f32, String> {
        let b = self.bytes(4)?;
        Ok(f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    }

    fn f64(&mut self) -> Result<f64, String> {
        let b = self.bytes(8)?;
        Ok(f64::from_bits(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ])))
    }

    fn name(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        let b = self.bytes(n)?;
        Ok(String::from_utf8_lossy(b).into_owned())
    }

    /// A `vec(...)`: a length, then that many elements.
    fn vec<T>(&mut self, mut f: impl FnMut(&mut Self) -> Result<T, String>) -> Result<Vec<T>, String> {
        let n = self.u32()? as usize;
        let mut out = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            out.push(f(self)?);
        }
        Ok(out)
    }

    fn limits(&mut self) -> Result<(u32, Option<u32>), String> {
        match self.byte()? {
            0x00 => Ok((self.u32()?, None)),
            0x01 => {
                let min = self.u32()?;
                Ok((min, Some(self.u32()?)))
            }
            other => Err(format!("limits flag 0x{other:02X} is not supported")),
        }
    }
}

/// Decode a module from its binary form.
pub fn decode_module(bytes: &[u8]) -> Result<Module, String> {
    if bytes.len() < 8 || &bytes[0..4] != b"\0asm" {
        return Err("the module does not start with the wasm magic".to_string());
    }
    if &bytes[4..8] != b"\x01\0\0\0" {
        return Err("only wasm version 1 is supported".to_string());
    }
    let mut m = Module {
        types: Vec::new(),
        imports: Vec::new(),
        import_funcs: Vec::new(),
        import_mem: None,
        memory: None,
        funcs: Vec::new(),
        globals: Vec::new(),
        exports: Vec::new(),
        start: None,
        data: Vec::new(),
    };
    let mut body_types: Vec<u32> = Vec::new();
    let mut c = Cur { b: bytes, p: 8 };
    while c.p < bytes.len() {
        let id = c.byte()?;
        let size = c.u32()? as usize;
        let start = c.p;
        let end = start + size;
        if end > bytes.len() {
            return Err("a section runs past the end of the module".to_string());
        }
        let mut s = Cur {
            b: &bytes[start..end],
            p: 0,
        };
        match id {
            // A custom section carries no semantics for the engine.
            0 => {}
            1 => {
                m.types = s.vec(|c| {
                    if c.byte()? != 0x60 {
                        return Err("a type that is not a function type is not supported".to_string());
                    }
                    let params = c.vec(|c| ValType::from_byte(c.byte()?))?;
                    let results = c.vec(|c| ValType::from_byte(c.byte()?))?;
                    Ok(FuncType { params, results })
                })?;
            }
            2 => {
                let count = s.u32()?;
                for _ in 0..count {
                    let module = s.name()?;
                    let name = s.name()?;
                    let kind = match s.byte()? {
                        0x00 => ImportKind::Func(s.u32()?),
                        0x02 => {
                            let (min, max) = s.limits()?;
                            ImportKind::Memory { min, max }
                        }
                        0x01 => return Err(format!("import {module}.{name}: a table import is not supported")),
                        0x03 => return Err(format!("import {module}.{name}: a global import is not supported")),
                        other => return Err(format!("import kind 0x{other:02X} is not supported")),
                    };
                    match &kind {
                        ImportKind::Func(ty) => m.import_funcs.push(*ty),
                        ImportKind::Memory { min, max } => m.import_mem = Some((*min, *max)),
                    }
                    m.imports.push(Import { module, name, kind });
                }
            }
            3 => body_types = s.vec(|c| c.u32())?,
            4 => return Err("a table section is not supported".to_string()),
            5 => {
                let n = s.u32()?;
                if n > 1 {
                    return Err("more than one memory is not supported".to_string());
                }
                if n == 1 {
                    m.memory = Some(s.limits()?);
                }
            }
            6 => {
                m.globals = s.vec(|c| {
                    let ty = ValType::from_byte(c.byte()?)?;
                    let mutable = match c.byte()? {
                        0x00 => false,
                        0x01 => true,
                        other => return Err(format!("global mutability 0x{other:02X}")),
                    };
                    let init = read_init(c, ty)?;
                    Ok(GlobalDef { ty, mutable, init })
                })?;
            }
            7 => {
                m.exports = s.vec(|c| {
                    let name = c.name()?;
                    let kind = match c.byte()? {
                        0x00 => ExportKind::Func,
                        0x02 => ExportKind::Memory,
                        0x03 => ExportKind::Global,
                        0x01 => return Err(format!("export {name}: a table export is not supported")),
                        other => return Err(format!("export kind 0x{other:02X} is not supported")),
                    };
                    let index = c.u32()?;
                    Ok(Export { name, kind, index })
                })?;
            }
            8 => m.start = Some(s.u32()?),
            9 => return Err("an element section is not supported".to_string()),
            10 => {
                let bodies: Vec<(Vec<ValType>, Vec<Instr>)> = s.vec(|c| {
                    let body_size = c.u32()? as usize;
                    let mut body = Cur {
                        b: c.bytes(body_size)?,
                        p: 0,
                    };
                    let mut locals = Vec::new();
                    let runs = body.u32()?;
                    for _ in 0..runs {
                        let n = body.u32()? as usize;
                        let ty = ValType::from_byte(body.byte()?)?;
                        if locals.len() + n > 50_000 {
                            return Err("too many locals".to_string());
                        }
                        locals.extend(std::iter::repeat(ty).take(n));
                    }
                    let instrs = decode_expr(&mut body)?;
                    if body.p != body.b.len() {
                        return Err("a function body has bytes after its final end".to_string());
                    }
                    Ok((locals, instrs))
                })?;
                if bodies.len() != body_types.len() {
                    return Err("the code section does not match the function section".to_string());
                }
                m.funcs = bodies
                    .into_iter()
                    .zip(body_types.iter())
                    .map(|((locals, body), ty)| Func { ty: *ty, locals, body })
                    .collect();
            }
            11 => {
                let count = s.u32()?;
                for _ in 0..count {
                    let flags = s.u32()?;
                    if flags != 0 {
                        return Err(format!("data segment flag {flags} is not supported"));
                    }
                    let offset = read_init(&mut s, ValType::I32)? as u32;
                    let n = s.u32()? as usize;
                    m.data.push(DataSegment {
                        offset,
                        bytes: s.bytes(n)?.to_vec(),
                    });
                }
            }
            12 => return Err("a data count section is not supported".to_string()),
            other => return Err(format!("section id {other} is not supported")),
        }
        // A section decoder that stops early has misread the module: the
        // section's own size is the truth, and leftover bytes are a bug or a
        // newer encoding this decoder must not pretend to understand.
        if s.p != s.b.len() {
            return Err(format!("section {id} was not fully read"));
        }
        c.p = end;
    }
    for f in &m.funcs {
        if f.ty as usize >= m.types.len() {
            return Err("a function names a type that does not exist".to_string());
        }
    }
    // A module with a function section but no code (or the reverse) is invalid,
    // and a truncated module lands exactly there.
    if m.funcs.len() != body_types.len() {
        return Err("the code section does not match the function section".to_string());
    }
    for export in &m.exports {
        let ok = match export.kind {
            ExportKind::Func => (export.index as usize) < m.func_count(),
            ExportKind::Memory => m.memory.is_some() || m.import_mem.is_some(),
            ExportKind::Global => (export.index as usize) < m.globals.len(),
        };
        if !ok {
            return Err(format!("export {} names an item that does not exist", export.name));
        }
    }
    Ok(m)
}

/// Read a constant init expression: one `const` (or `global.get`) and `end`.
fn read_init(c: &mut Cur, ty: ValType) -> Result<u64, String> {
    let op = c.byte()?;
    let bits = match (op, ty) {
        (0x41, ValType::I32) => c.i32()? as u32 as u64,
        (0x42, ValType::I64) => c.i64()? as u64,
        (0x43, ValType::F32) => c.f32()?.to_bits() as u64,
        (0x44, ValType::F64) => c.f64()?.to_bits(),
        _ => return Err(format!("init expression opcode 0x{op:02X} is not supported")),
    };
    if c.byte()? != 0x0B {
        return Err("an init expression must end with end".to_string());
    }
    Ok(bits)
}

/// A block type: empty, or one result type. Multi-value blocks are not
/// supported.
fn block_type(c: &mut Cur) -> Result<Option<ValType>, String> {
    match c.byte()? {
        0x40 => Ok(None),
        b => ValType::from_byte(b).map(Some),
    }
}

/// Decode instructions until the matching `end`, which is pushed.
fn decode_expr(c: &mut Cur) -> Result<Vec<Instr>, String> {
    let mut out = Vec::new();
    match decode_seq(c, &mut out)? {
        Stop::End => {}
        Stop::Else => return Err("else outside an if".to_string()),
    }
    Ok(out)
}

enum Stop {
    End,
    Else,
}

fn decode_seq(c: &mut Cur, out: &mut Vec<Instr>) -> Result<Stop, String> {
    loop {
        let op = c.byte()?;
        match op {
            0x0B => {
                out.push(Instr::End);
                return Ok(Stop::End);
            }
            0x05 => return Ok(Stop::Else),
            0x02 | 0x03 => {
                block_type(c)?;
                let at = out.len();
                out.push(if op == 0x02 {
                    Instr::Block { end: 0 }
                } else {
                    Instr::Loop { end: 0 }
                });
                match decode_seq(c, out)? {
                    Stop::End => {}
                    Stop::Else => return Err("else outside an if".to_string()),
                }
                let end = out.len() - 1;
                out[at] = if op == 0x02 {
                    Instr::Block { end }
                } else {
                    Instr::Loop { end }
                };
            }
            0x04 => {
                block_type(c)?;
                let at = out.len();
                out.push(Instr::If {
                    then_end: 0,
                    end: 0,
                    has_else: false,
                });
                let has_else = match decode_seq(c, out)? {
                    Stop::End => false,
                    Stop::Else => true,
                };
                if has_else {
                    let else_at = out.len();
                    out.push(Instr::Else { end: 0 });
                    match decode_seq(c, out)? {
                        Stop::End => {}
                        Stop::Else => return Err("a second else in one if".to_string()),
                    }
                    let end = out.len() - 1;
                    out[else_at] = Instr::Else { end };
                    out[at] = Instr::If {
                        then_end: else_at,
                        end,
                        has_else: true,
                    };
                } else {
                    let end = out.len() - 1;
                    out[at] = Instr::If {
                        then_end: end,
                        end,
                        has_else: false,
                    };
                }
            }
            0x0C => out.push(Instr::Br(c.u32()?)),
            0x0D => out.push(Instr::BrIf(c.u32()?)),
            0x0E => {
                let targets = c.vec(|c| c.u32())?;
                out.push(Instr::BrTable(targets, c.u32()?));
            }
            0x0F => out.push(Instr::Return),
            0x10 => out.push(Instr::Call(c.u32()?)),
            0x00 => out.push(Instr::Unreachable),
            0x01 => out.push(Instr::Nop),
            0x1A => out.push(Instr::Drop),
            0x1B => out.push(Instr::Select),
            0x20 => out.push(Instr::LocalGet(c.u32()?)),
            0x21 => out.push(Instr::LocalSet(c.u32()?)),
            0x22 => out.push(Instr::LocalTee(c.u32()?)),
            0x23 => out.push(Instr::GlobalGet(c.u32()?)),
            0x24 => out.push(Instr::GlobalSet(c.u32()?)),
            0x28..=0x35 => {
                // load: memarg (align, offset)
                let _align = c.u32()?;
                out.push(Instr::Load(op, c.u32()?));
            }
            0x36..=0x3E => {
                let _align = c.u32()?;
                out.push(Instr::Store(op, c.u32()?));
            }
            0x3F => {
                if c.byte()? != 0 {
                    return Err("memory.size with a memory index is not supported".to_string());
                }
                out.push(Instr::MemorySize);
            }
            0x40 => {
                if c.byte()? != 0 {
                    return Err("memory.grow with a memory index is not supported".to_string());
                }
                out.push(Instr::MemoryGrow);
            }
            0x41 => out.push(Instr::I32Const(c.i32()?)),
            0x42 => out.push(Instr::I64Const(c.i64()?)),
            0x43 => out.push(Instr::F32Const(c.f32()?)),
            0x44 => out.push(Instr::F64Const(c.f64()?)),
            // Every numeric instruction with no immediate.
            0x45..=0xC4 => out.push(Instr::Num(op)),
            other => {
                return Err(format!(
                    "instruction 0x{other:02X} is not implemented by this engine"
                ))
            }
        }
    }
}
