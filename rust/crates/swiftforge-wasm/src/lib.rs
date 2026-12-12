//! The `WebAssembly` global: module compilation, instantiation, memory and the
//! JS wrappers around them.
//!
//! A compiled module is kept in a thread-local registry keyed by the `__id`
//! property of its JS `WebAssembly.Module` object, so a page cannot forge a
//! module from an arbitrary object and the decoder runs once per module. The
//! linear memory is a real `ArrayBuffer` inside this engine, so `new DataView(memory.buffer)`
//! reads the bytes the module wrote.
//!
//! Absent on purpose (see `docs/standards/js.md`): tables and `call_indirect`,
//! reference types, SIMD, threads/atomics, exception handling, `BigInt64Array`
//! values, `WebAssembly.compile`/`compileStreaming`/`instantiateStreaming`,
//! `Table`, `Global` and `Tag`.

pub(crate) mod decode;
pub(crate) mod exec;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{gc_function, Error, NativeHost, Result};
use swiftforge_js::value::{Function, Value};
use decode::{ExportKind, Module};
use exec::{elements_len, new_array_buffer, Instance, PAGE};

thread_local! {
    /// Compiled modules by the id a `WebAssembly.Module` object carries.
    static MODULES: RefCell<HashMap<u64, Rc<Module>>> = RefCell::new(HashMap::new());
    static NEXT_MODULE_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

fn register(m: Rc<Module>) -> u64 {
    let id = NEXT_MODULE_ID.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    });
    MODULES.with(|r| r.borrow_mut().insert(id, m));
    id
}

fn module_of(v: &Value) -> Option<Rc<Module>> {
    let Value::Object(o) = v else { return None };
    let id = {
        let o = o.borrow();
        match o.get("__id") {
            Some(Value::Number(n)) => *n as u64,
            _ => return None,
        }
    };
    MODULES.with(|r| r.borrow().get(&id).cloned())
}

/// The bytes of an `ArrayBuffer` or a `Uint8Array`, which is what a
/// `BufferSource` argument is in this engine.
fn buffer_bytes(v: &Value) -> Option<Vec<u8>> {
    let Value::Object(o) = v else { return None };
    let o = o.borrow();
    if !(o.class == "ArrayBuffer" || o.class == "Uint8Array" || o.is_array) {
        return None;
    }
    Some(o.elements.iter().map(|v| v.to_number() as u8).collect())
}

fn bytes_arg(v: Option<&Value>) -> Result<Vec<u8>> {
    v.and_then(buffer_bytes)
        .ok_or_else(|| Error::new("TypeError: a wasm BufferSource is required"))
}

fn native(
    f: impl Fn(&mut dyn NativeHost, Value, Vec<Value>) -> Result<Value> + 'static,
) -> Value {
    Value::Function(gc_function(Function::Native(Box::new(f))))
}

/// A property of a descriptor object, read through the interpreter so a getter
/// on it runs.
fn prop(it: &mut dyn NativeHost, obj: &Value, key: &str) -> Result<Value> {
    it.get_member(obj, key)
}

/// The 64 bits a JS value names for an `i64`, read the way `ToBigInt` reads
/// it: a `BigInt` keeps its low 64 bits and a boolean is 0 or 1. A number is
/// a `TypeError`, as the JS API says: a page converts it itself (`BigInt(x)`),
/// because a silent conversion would round past 2^53.
pub(crate) fn i64_bits(v: &Value) -> Result<u64> {
    match v {
        Value::BigInt(big) => Ok(big.as_uint_n(64).to_u64().unwrap_or(0)),
        Value::Bool(b) => Ok(u64::from(*b)),
        _ => Err(Error::new(
            "TypeError: an i64 parameter takes a BigInt, not this value",
        )),
    }
}

/// An `i64` on its way to a page, as the `BigInt` the JS API asks for.
pub(crate) fn bigint_value(v: i64) -> Value {
    Value::bigint(&v.to_string())
}

/// Convert an argument to the bits a parameter type expects. An `i64`
/// parameter takes a `BigInt`; every other type goes through `ToNumber`.
fn arg_bits(ty: decode::ValType, v: &Value) -> Result<u64> {
    use decode::ValType::*;
    Ok(match ty {
        I32 => v.to_number() as i64 as i32 as u32 as u64,
        I64 => i64_bits(v)?,
        F32 => (v.to_number() as f32).to_bits() as u64,
        F64 => v.to_number().to_bits(),
    })
}

fn result_value(ty: decode::ValType, bits: u64) -> Value {
    use decode::ValType::*;
    match ty {
        I32 => Value::Number(bits as u32 as i32 as f64),
        I64 => bigint_value(bits as i64),
        F32 => Value::Number(f32::from_bits(bits as u32) as f64),
        F64 => Value::Number(f64::from_bits(bits)),
    }
}

/// Build the `exports` object of an instance.
fn build_exports(inst: &Rc<Instance>) -> Result<Value> {
    let exports = Value::object();
    let module = inst.module.clone();
    for export in &module.exports {
        let value = match export.kind {
            ExportKind::Func => {
                let inst = inst.clone();
                let idx = export.index;
                let ty = module
                    .func_type(idx)
                    .cloned()
                    .ok_or_else(|| Error::new("LinkError: an export names a missing function"))?;
                native(move |it, _t, args| {
                    let mut bits = Vec::with_capacity(ty.params.len());
                    for (i, ty) in ty.params.iter().enumerate() {
                        bits.push(arg_bits(*ty, args.get(i).unwrap_or(&Value::Undefined))?);
                    }
                    let out = inst.call(it, idx, &bits)?;
                    Ok(match out.len() {
                        0 => Value::Undefined,
                        1 => result_value(ty.results[0], out[0]),
                        _ => Value::array(
                            out.iter()
                                .zip(&ty.results)
                                .map(|(bits, ty)| result_value(*ty, *bits))
                                .collect(),
                        ),
                    })
                })
            }
            ExportKind::Memory => inst.memory.clone().unwrap_or(Value::Undefined),
            ExportKind::Global => {
                let bits = inst.global_value(export.index).unwrap_or(0);
                // A global of type `i64` is a BigInt on the other side, like a
                // result of that type.
                match module.globals.get(export.index as usize).map(|g| g.ty) {
                    Some(decode::ValType::I64) => bigint_value(bits as i64),
                    _ => Value::Number(bits as i64 as f64),
                }
            }
        };
        exports.as_object().borrow_mut().set(&export.name, value);
    }
    Ok(exports)
}

/// `WebAssembly.Memory({ initial, maximum })`, whose `buffer` is an
/// `ArrayBuffer` in this engine.
fn memory_object(initial: usize, maximum: Option<usize>) -> Value {
    let buffer = new_array_buffer(initial * PAGE);
    let mem = Value::object();
    {
        let mut o = mem.as_object().borrow_mut();
        o.class = "WebAssembly.Memory".to_string();
        o.set("buffer", buffer.clone());
    }
    let buf = buffer.clone();
    mem.as_object().borrow_mut().set(
        "grow",
        native(move |_it, _t, a| {
            let delta = a.first().map(|v| v.to_number()).unwrap_or(0.0);
            if delta < 0.0 || delta.fract() != 0.0 {
                return Err(Error::new("RangeError: an invalid memory growth"));
            }
            let Value::Object(o) = &buf else {
                return Err(Error::new("RangeError: the memory has no buffer"));
            };
            let mut o = o.borrow_mut();
            let pages = o.elements.len() / PAGE;
            let want = pages + delta as usize;
            if let Some(max) = maximum {
                if want > max {
                    return Err(Error::new("RangeError: the memory's maximum is exceeded"));
                }
            }
            o.elements.resize(want * PAGE, Value::Number(0.0));
            o.set("byteLength", Value::Number((want * PAGE) as f64));
            Ok(Value::Number(pages as f64))
        }),
    );
    mem
}

/// Define the host's `WebAssembly` global on `interp`.
///
/// The JS engine no longer installs it: WebAssembly is a Web API, so the host
/// that owns a page (`swiftforge-webapi`) calls this for every interpreter it
/// runs, the main document and each iframe alike. An interpreter that never
/// calls it simply has no `WebAssembly` binding.
pub fn install(interp: &mut dyn NativeHost) {
    {
        let module_ctor = native(|_it, _t, a| {
            let bytes = bytes_arg(a.first())?;
            let m = decode::decode_module(&bytes)
                .map_err(|e| Error::new(format!("CompileError: {e}")))?;
            let id = register(Rc::new(m));
            let obj = Value::object();
            {
                let mut o = obj.as_object().borrow_mut();
                o.class = "WebAssembly.Module".to_string();
                o.set("__id", Value::Number(id as f64));
            }
            Ok(obj)
        });
        let validate = native(|_it, _t, a| {
            let ok = bytes_arg(a.first())
                .map(|bytes| decode::decode_module(&bytes).is_ok())
                .unwrap_or(false);
            Ok(Value::Bool(ok))
        });

        let instance_ctor = native(|it, _t, a| {
            let m = module_of(a.first().unwrap_or(&Value::Undefined))
                .ok_or_else(|| Error::new("TypeError: the first argument is not a WebAssembly.Module"))?;
            let imports = a.get(1).cloned().unwrap_or(Value::Undefined);
            let inst = Rc::new(Instance::instantiate(it, m, &imports)?);
            let exports = build_exports(&inst)?;
            let obj = Value::object();
            {
                let mut o = obj.as_object().borrow_mut();
                o.class = "WebAssembly.Instance".to_string();
                o.set("exports", exports);
            }
            Ok(obj)
        });

        let compile = |it: &mut dyn NativeHost, a: &[Value]| -> Result<Value> {
            let bytes = bytes_arg(a.first())?;
            let m = decode::decode_module(&bytes)
                .map_err(|e| Error::new(format!("CompileError: {e}")))?;
            let id = register(Rc::new(m));
            let obj = Value::object();
            {
                let mut o = obj.as_object().borrow_mut();
                o.class = "WebAssembly.Module".to_string();
                o.set("__id", Value::Number(id as f64));
            }
            let _ = it;
            Ok(obj)
        };

        let instantiate = native(move |it, _t, a| {
            let first = a.first().cloned().unwrap_or(Value::Undefined);
            let imports = a.get(1).cloned().unwrap_or(Value::Undefined);
            let promise = it.new_promise();
            // Compilation is synchronous here, so the promise is settled before
            // it is returned; its handlers still run as microtasks, which is
            // what a page's `await` observes.
            let result = (|| -> Result<Value> {
                let m = match module_of(&first) {
                    Some(m) => m,
                    None => {
                        let bytes = bytes_arg(Some(&first))?;
                        Rc::new(
                            decode::decode_module(&bytes)
                                .map_err(|e| Error::new(format!("CompileError: {e}")))?,
                        )
                    }
                };
                let inst = Rc::new(Instance::instantiate(it, m, &imports)?);
                let exports = build_exports(&inst)?;
                let out = Value::object();
                out.as_object().borrow_mut().set("instance", {
                    let i = Value::object();
                    {
                        let mut o = i.as_object().borrow_mut();
                        o.class = "WebAssembly.Instance".to_string();
                        o.set("exports", exports);
                    }
                    i
                });
                let module_obj = Value::object();
                {
                    let mut o = module_obj.as_object().borrow_mut();
                    o.class = "WebAssembly.Module".to_string();
                    o.set("__id", Value::Number(register(inst.module.clone()) as f64));
                }
                out.as_object().borrow_mut().set("module", module_obj);
                Ok(out)
            })();
            match result {
                Ok(v) => it.resolve_promise(promise.clone(), v)?,
                Err(e) => {
                    let ev = it.take_error_value(&e);
                    it.reject_promise(promise.clone(), ev)?;
                }
            }
            Ok(Value::Promise(promise))
        });

        let memory_ctor = native(|it, _t, a| {
            let desc = a.first().cloned().unwrap_or(Value::Undefined);
            let initial = prop(it, &desc, "initial")?.to_number();
            if !initial.is_finite() || initial < 0.0 {
                return Err(Error::new("RangeError: WebAssembly.Memory needs an initial size"));
            }
            let maximum = prop(it, &desc, "maximum")?.to_number();
            let max = if maximum.is_finite() && maximum >= 0.0 {
                Some(maximum as usize)
            } else {
                None
            };
            Ok(memory_object(initial as usize, max))
        });

        let wasm = Value::object();
        {
            let mut o = wasm.as_object().borrow_mut();
            o.class = "WebAssembly".to_string();
            o.set("Module", module_ctor);
            o.set("Instance", instance_ctor);
            o.set("Memory", memory_ctor);
            o.set("compile", native(move |it, _t, a| compile(it, &a)));
            o.set("instantiate", instantiate);
            o.set("validate", validate);
        }
        interp.define_global("WebAssembly", wasm);
    }
}
