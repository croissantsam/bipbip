//! The shader and program objects a page creates: source, compile, attach,
//! link, the parameter queries and `useProgram`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::shader;
use super::super::state::*;
use super::super::{gl_object, object_id};

/// Install the shader and program methods, in the order the context shows them.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_create_shader(o, state.clone());
    set_shader_source(o, state.clone());
    set_compile_shader(o, state.clone());
    set_shader_parameter(o, state.clone());
    set_shader_info_log(o, state.clone());
    set_attach_shader(o, state.clone());
    set_create_program(o, state.clone());
    set_link_program(o, state.clone());
    set_program_parameter(o, state.clone());
    set_program_info_log(o, state.clone());
    set_use_program(o, state.clone());
    set_delete_no_ops(o);
}

fn set_create_shader(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "createShader",
        native(move |_i, _t, a| {
            let kind = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if kind != VERTEX_SHADER && kind != FRAGMENT_SHADER {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Null);
            }
            let id = s.alloc_id();
            s.shaders.insert(
                id,
                Shader {
                    kind,
                    source: String::new(),
                    parsed: None,
                    log: String::new(),
                    ok: false,
                },
            );
            Ok(gl_object("WebGLShader", id))
        }),
    );
}

fn set_shader_source(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "shaderSource",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                state.borrow_mut().set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let src = a.get(1).map(|v| v.to_string()).unwrap_or_default();
            let mut s = state.borrow_mut();
            match s.shaders.get_mut(&id) {
                Some(shader) => shader.source = src,
                None => s.set_error(INVALID_VALUE),
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_compile_shader(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "compileShader",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                state.borrow_mut().set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let mut s = state.borrow_mut();
            let Some(shader) = s.shaders.get_mut(&id) else {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let stage = if shader.kind == VERTEX_SHADER {
                shader::Stage::Vertex
            } else {
                shader::Stage::Fragment
            };
            match shader::parse(&shader.source, stage) {
                Ok(parsed) => {
                    shader.parsed = Some(parsed);
                    shader.ok = true;
                    shader.log.clear();
                }
                Err(message) => {
                    shader.parsed = None;
                    shader.ok = false;
                    shader.log = message;
                }
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_shader_parameter(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getShaderParameter",
        native(move |_i, _t, a| {
            let id = a.first().and_then(object_id);
            let pname = a.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
            let mut s = state.borrow_mut();
            let Some(shader) = id.and_then(|id| s.shaders.get(&id)) else {
                return Ok(Value::Null);
            };
            let (answer, known) = match pname {
                COMPILE_STATUS => (Value::Bool(shader.ok), true),
                DELETE_STATUS => (Value::Bool(false), true),
                SHADER_TYPE => (Value::Number(f64::from(shader.kind)), true),
                _ => (Value::Null, false),
            };
            if !known {
                s.set_error(INVALID_ENUM);
            }
            Ok(answer)
        }),
    );
}

fn set_shader_info_log(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getShaderInfoLog",
        native(move |_i, _t, a| {
            let s = state.borrow();
            let log = a
                .first()
                .and_then(object_id)
                .and_then(|id| s.shaders.get(&id))
                .map(|shader| shader.log.clone())
                .unwrap_or_default();
            Ok(Value::string(&log))
        }),
    );
}

fn set_attach_shader(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "attachShader",
        native(move |_i, _t, a| {
            let program = a.first().and_then(object_id);
            let shader = a.get(1).and_then(object_id);
            let (Some(program), Some(shader)) = (program, shader) else {
                state.borrow_mut().set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let mut s = state.borrow_mut();
            // Read the shader before borrowing the program mutably: both
            // live in the same `GlState`.
            let Some((kind, parsed)) = s
                .shaders
                .get(&shader)
                .map(|sh| (sh.kind, sh.parsed.clone()))
            else {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let Some(entry) = s.programs.get_mut(&program) else {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            if kind == VERTEX_SHADER {
                entry.vertex = parsed;
            } else {
                entry.fragment = parsed;
            }
            entry.linked = false;
            Ok(Value::Undefined)
        }),
    );
}

fn set_create_program(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "createProgram",
        native(move |_i, _t, _a| {
            let mut s = state.borrow_mut();
            let id = s.alloc_id();
            s.programs.insert(
                id,
                Program {
                    vertex: None,
                    fragment: None,
                    log: String::new(),
                    linked: false,
                },
            );
            Ok(gl_object("WebGLProgram", id))
        }),
    );
}

fn set_link_program(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "linkProgram",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                state.borrow_mut().set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let mut s = state.borrow_mut();
            let message = {
                let Some(program) = s.programs.get(&id) else {
                    s.set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                };
                match (&program.vertex, &program.fragment) {
                    (Some(v), Some(f)) if v.stage == shader::Stage::Vertex && f.stage == shader::Stage::Fragment => {
                        Some((true, String::new()))
                    }
                    (None, Some(_)) => Some((false, "the program has no compiled vertex shader".to_string())),
                    (_, None) => Some((false, "the program has no compiled fragment shader".to_string())),
                    _ => Some((false, "the two shaders are attached to the wrong stages".to_string())),
                }
            };
            if let (Some(program), Some((linked, log))) = (s.programs.get_mut(&id), message) {
                program.linked = linked;
                program.log = log;
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_program_parameter(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getProgramParameter",
        native(move |_i, _t, a| {
            let id = a.first().and_then(object_id);
            let pname = a.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
            let s = state.borrow();
            let Some(program) = id.and_then(|id| s.programs.get(&id)) else {
                return Ok(Value::Null);
            };
            let uniforms: std::collections::HashSet<&String> = program
                .vertex
                .iter()
                .chain(program.fragment.iter())
                .flat_map(|stage| stage.uniforms.iter())
                .collect();
            Ok(match pname {
                LINK_STATUS => Value::Bool(program.linked),
                DELETE_STATUS => Value::Bool(false),
                ACTIVE_UNIFORMS => Value::Number(uniforms.len() as f64),
                ACTIVE_ATTRIBUTES => Value::Number(
                    program
                        .vertex
                        .as_ref()
                        .map(|v| v.attributes.len())
                        .unwrap_or(0) as f64,
                ),
                _ => Value::Null,
            })
        }),
    );
}

fn set_program_info_log(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getProgramInfoLog",
        native(move |_i, _t, a| {
            let s = state.borrow();
            let log = a
                .first()
                .and_then(object_id)
                .and_then(|id| s.programs.get(&id))
                .map(|p| p.log.clone())
                .unwrap_or_default();
            Ok(Value::string(&log))
        }),
    );
}

fn set_use_program(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "useProgram",
        native(move |_i, _t, a| {
            let mut s = state.borrow_mut();
            match a.first() {
                None | Some(Value::Null) => s.current_program = None,
                Some(v) => match object_id(v) {
                    Some(id) if s.programs.contains_key(&id) => s.current_program = Some(id),
                    _ => s.set_error(INVALID_VALUE),
                },
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_delete_no_ops(o: &mut Object) {
    for name in ["deleteShader", "deleteProgram", "deleteBuffer"] {
        o.set(name, native(move |_i, _t, _a| Ok(Value::Undefined)));
    }
}
