//! WebGL 1 on the software rasterizer: the context object and its methods.
//!
//! There is no GPU backend (plan step 10, `AGENTS.md` rule 1). The drawing
//! buffer is the canvas surface, the vertex shader runs in `shader.rs`, and the
//! triangles are filled by `canvas.rs`'s `paint_triangles`, so a WebGL draw
//! reaches the page through the same path a 2D canvas does.
//!
//! What the subset does NOT carry is stated here rather than faked: varyings
//! (a fragment colour comes from the uniforms), textures, depth and stencil,
//! `drawElements` with a type other than `UNSIGNED_SHORT`, `texImage2D`, and
//! every `getExtension`. A call outside it sets an error or is absent, and a
//! shader outside the subset fails `compileShader` with an info log.

use std::cell::RefCell;
use std::rc::Rc;

use super::canvas::{native, CanvasSurface};
use super::*;

mod draw;
mod shader;
mod state;

use state::*;

/// Read a JS array or typed array as numbers.
fn floats(v: &Value) -> Option<Vec<f32>> {
    match v {
        Value::Object(o) => {
            let b = o.borrow();
            Some(b.elements.iter().map(|e| e.to_number() as f32).collect())
        }
        _ => None,
    }
}

/// The id a `createShader`/`createBuffer`/`createProgram` object carries.
fn object_id(v: &Value) -> Option<u32> {
    match v {
        Value::Object(o) => match o.borrow().get("__glid") {
            Some(Value::Number(n)) => Some(*n as u32),
            _ => None,
        },
        _ => None,
    }
}

fn gl_object(class: &str, id: u32) -> Value {
    let v = Value::object();
    if let Value::Object(o) = &v {
        let mut b = o.borrow_mut();
        b.class = class.to_string();
        b.set("__glid", Value::Number(f64::from(id)));
    }
    v
}

/// `(program id, uniform name)` from a `getUniformLocation` result.
fn location(v: &Value) -> Option<(u32, String)> {
    let Value::Object(o) = v else { return None };
    let b = o.borrow();
    let program = match b.get("__glprog") {
        Some(Value::Number(n)) => *n as u32,
        _ => return None,
    };
    let name = match b.get("__glname") {
        Some(Value::String(s)) => s.to_string(),
        _ => return None,
    };
    Some((program, name))
}

/// The WebGL context for one `<canvas>` element. One per element, like the 2D
/// context: a second `getContext("webgl")` answers the same object.
pub(crate) fn context_webgl(canvas: Value, surface: Rc<RefCell<CanvasSurface>>) -> Value {
    let obj = Rc::new(RefCell::new(Object::new("WebGLRenderingContext")));
    let value = Value::Object(obj.clone());
    let state = Rc::new(RefCell::new(GlState::new(surface)));

    {
        let mut o = obj.borrow_mut();
        o.set("canvas", canvas);
        let (w, h) = {
            let surface = state.borrow().surface.clone();
            let s = surface.borrow();
            (s.width(), s.height())
        };
        o.set("drawingBufferWidth", Value::Number(f64::from(w)));
        o.set("drawingBufferHeight", Value::Number(f64::from(h)));
        for (name, id) in CONSTANTS {
            o.set(name, Value::Number(f64::from(*id)));
        }
        install(&mut o, state.clone());
    }
    value
}

/// The constants a page reads off the context. The values are the ones the
/// WebGL specification fixes.
const CONSTANTS: &[(&str, u32)] = &[
    ("COLOR_BUFFER_BIT", COLOR_BUFFER_BIT),
    ("DEPTH_BUFFER_BIT", DEPTH_BUFFER_BIT),
    ("STENCIL_BUFFER_BIT", STENCIL_BUFFER_BIT),
    ("DEPTH_TEST", DEPTH_TEST),
    ("BLEND", BLEND),
    ("VERSION", VERSION),
    ("VENDOR", VENDOR),
    ("RENDERER", RENDERER),
    ("SHADING_LANGUAGE_VERSION", SHADING_LANGUAGE_VERSION),
    ("MAX_TEXTURE_SIZE", MAX_TEXTURE_SIZE),
    ("MAX_VIEWPORT_DIMS", MAX_VIEWPORT_DIMS),
    ("COLOR_CLEAR_VALUE", COLOR_CLEAR_VALUE),
    ("COLOR_WRITEMASK", COLOR_WRITEMASK),
    ("VIEWPORT", VIEWPORT),
    ("ARRAY_BUFFER", ARRAY_BUFFER),
    ("ELEMENT_ARRAY_BUFFER", ELEMENT_ARRAY_BUFFER),
    ("STATIC_DRAW", STATIC_DRAW),
    ("DYNAMIC_DRAW", DYNAMIC_DRAW),
    ("STREAM_DRAW", STREAM_DRAW),
    ("FLOAT", FLOAT),
    ("UNSIGNED_BYTE", UNSIGNED_BYTE),
    ("UNSIGNED_SHORT", UNSIGNED_SHORT),
    ("POINTS", POINTS),
    ("LINES", LINES),
    ("LINE_LOOP", LINE_LOOP),
    ("LINE_STRIP", LINE_STRIP),
    ("TRIANGLES", TRIANGLES),
    ("TRIANGLE_STRIP", TRIANGLE_STRIP),
    ("TRIANGLE_FAN", TRIANGLE_FAN),
    ("VERTEX_SHADER", VERTEX_SHADER),
    ("FRAGMENT_SHADER", FRAGMENT_SHADER),
    ("COMPILE_STATUS", COMPILE_STATUS),
    ("LINK_STATUS", LINK_STATUS),
    ("DELETE_STATUS", DELETE_STATUS),
    ("ACTIVE_UNIFORMS", ACTIVE_UNIFORMS),
    ("ACTIVE_ATTRIBUTES", ACTIVE_ATTRIBUTES),
    ("SHADER_TYPE", SHADER_TYPE),
    ("RGBA", RGBA),
    ("NO_ERROR", NO_ERROR),
    ("INVALID_ENUM", INVALID_ENUM),
    ("INVALID_VALUE", INVALID_VALUE),
    ("INVALID_OPERATION", INVALID_OPERATION),
];

fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    // ---- state ----
    {
        let st = state.clone();
        o.set(
            "clearColor",
            native(move |_i, _t, a| {
                let mut s = st.borrow_mut();
                for (i, slot) in s.clear_colour.iter_mut().enumerate() {
                    *slot = a.get(i).map(|v| v.to_number() as f32).unwrap_or(0.0).clamp(0.0, 1.0);
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "clear",
            native(move |_i, _t, a| {
                let mask = a.first().map(|v| v.to_number() as u32).unwrap_or(COLOR_BUFFER_BIT);
                // This context has no depth or stencil buffer, so only the
                // colour bit has anything to clear.
                if mask & COLOR_BUFFER_BIT != 0 {
                    let mut s = st.borrow_mut();
                    let colour = s.clear_colour;
                    s.surface.borrow_mut().clear(colour);
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "viewport",
            native(move |_i, _t, a| {
                let v: Vec<i32> = (0..4)
                    .map(|i| a.get(i).map(|x| x.to_number() as i32).unwrap_or(0))
                    .collect();
                let mut s = st.borrow_mut();
                if v[2] < 0 || v[3] < 0 {
                    s.set_error(INVALID_VALUE);
                } else {
                    s.viewport = [v[0], v[1], v[2], v[3]];
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "colorMask",
            native(move |_i, _t, a| {
                let mut s = st.borrow_mut();
                for (i, slot) in s.color_mask.iter_mut().enumerate() {
                    *slot = matches!(a.get(i), Some(Value::Bool(true)));
                }
                Ok(Value::Undefined)
            }),
        );
    }
    for name in ["enable", "disable"] {
        let st = state.clone();
        let on = name == "enable";
        o.set(
            name,
            native(move |_i, _t, a| {
                let cap = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let mut s = st.borrow_mut();
                match cap {
                    BLEND => s.blend = on,
                    DEPTH_TEST => s.depth_test = on,
                    // A capability this context does not have is an enum
                    // error, not a silent success.
                    _ => s.set_error(INVALID_ENUM),
                }
                Ok(Value::Undefined)
            }),
        );
    }
    for name in ["scissor", "depthMask", "clearDepth", "flush", "finish", "bindTexture"] {
        o.set(name, native(move |_i, _t, _a| Ok(Value::Undefined)));
    }
    o.set("isContextLost", native(move |_i, _t, _a| Ok(Value::Bool(false))));
    {
        let st = state.clone();
        o.set(
            "getError",
            native(move |_i, _t, _a| {
                let code = st.borrow_mut().take_error();
                Ok(Value::Number(f64::from(code)))
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "getParameter",
            native(move |_i, _t, a| {
                let name = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let s = st.borrow();
                Ok(match name {
                    VERSION => Value::string("WebGL 1.0 (SwiftForge software rasterizer)"),
                    VENDOR => Value::string("SwiftForge"),
                    RENDERER => Value::string("SwiftForge software rasterizer"),
                    SHADING_LANGUAGE_VERSION => Value::string("WebGL GLSL ES 1.0 (subset)"),
                    MAX_TEXTURE_SIZE => Value::Number(4096.0),
                    MAX_VIEWPORT_DIMS => Value::array(vec![
                        Value::Number(f64::from(s.surface.borrow().width())),
                        Value::Number(f64::from(s.surface.borrow().height())),
                    ]),
                    COLOR_CLEAR_VALUE => Value::array(
                        s.clear_colour.iter().map(|c| Value::Number(f64::from(*c))).collect(),
                    ),
                    COLOR_WRITEMASK => Value::array(
                        s.color_mask.iter().map(|m| Value::Bool(*m)).collect(),
                    ),
                    VIEWPORT => Value::array(
                        s.viewport.iter().map(|v| Value::Number(f64::from(*v))).collect(),
                    ),
                    _ => Value::Null,
                })
            }),
        );
    }
    o.set(
        "getExtension",
        native(move |_i, _t, _a| Ok(Value::Null)),
    );
    o.set(
        "getSupportedExtensions",
        native(move |_i, _t, _a| Ok(Value::array(Vec::new()))),
    );

    // ---- shaders and programs ----
    {
        let st = state.clone();
        o.set(
            "createShader",
            native(move |_i, _t, a| {
                let kind = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let mut s = st.borrow_mut();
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
    {
        let st = state.clone();
        o.set(
            "shaderSource",
            native(move |_i, _t, a| {
                let Some(id) = a.first().and_then(object_id) else {
                    st.borrow_mut().set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                };
                let src = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                let mut s = st.borrow_mut();
                match s.shaders.get_mut(&id) {
                    Some(shader) => shader.source = src,
                    None => s.set_error(INVALID_VALUE),
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "compileShader",
            native(move |_i, _t, a| {
                let Some(id) = a.first().and_then(object_id) else {
                    st.borrow_mut().set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                };
                let mut s = st.borrow_mut();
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
    {
        let st = state.clone();
        o.set(
            "getShaderParameter",
            native(move |_i, _t, a| {
                let id = a.first().and_then(object_id);
                let pname = a.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
                let mut s = st.borrow_mut();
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
    {
        let st = state.clone();
        o.set(
            "getShaderInfoLog",
            native(move |_i, _t, a| {
                let s = st.borrow();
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
    {
        let st = state.clone();
        o.set(
            "attachShader",
            native(move |_i, _t, a| {
                let program = a.first().and_then(object_id);
                let shader = a.get(1).and_then(object_id);
                let (Some(program), Some(shader)) = (program, shader) else {
                    st.borrow_mut().set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                };
                let mut s = st.borrow_mut();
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
    {
        let st = state.clone();
        o.set(
            "createProgram",
            native(move |_i, _t, _a| {
                let mut s = st.borrow_mut();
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
    {
        let st = state.clone();
        o.set(
            "linkProgram",
            native(move |_i, _t, a| {
                let Some(id) = a.first().and_then(object_id) else {
                    st.borrow_mut().set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                };
                let mut s = st.borrow_mut();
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
    {
        let st = state.clone();
        o.set(
            "getProgramParameter",
            native(move |_i, _t, a| {
                let id = a.first().and_then(object_id);
                let pname = a.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
                let s = st.borrow();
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
    {
        let st = state.clone();
        o.set(
            "getProgramInfoLog",
            native(move |_i, _t, a| {
                let s = st.borrow();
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
    {
        let st = state.clone();
        o.set(
            "useProgram",
            native(move |_i, _t, a| {
                let mut s = st.borrow_mut();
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
    for name in ["deleteShader", "deleteProgram", "deleteBuffer"] {
        o.set(name, native(move |_i, _t, _a| Ok(Value::Undefined)));
    }
    {
        let st = state.clone();
        o.set(
            "getAttribLocation",
            native(move |_i, _t, a| {
                let id = a.first().and_then(object_id);
                let name = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                let s = st.borrow();
                let index = id
                    .and_then(|id| s.programs.get(&id))
                    .and_then(|p| p.vertex.as_ref())
                    .and_then(|v| v.attributes.iter().position(|n| *n == name));
                Ok(Value::Number(index.map(|i| i as f64).unwrap_or(-1.0)))
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "getUniformLocation",
            native(move |_i, _t, a| {
                let id = a.first().and_then(object_id);
                let name = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                let s = st.borrow();
                let declared = id.and_then(|id| s.programs.get(&id)).is_some_and(|p| {
                    p.vertex
                        .iter()
                        .chain(p.fragment.iter())
                        .any(|stage| stage.uniforms.contains(&name))
                });
                if !declared {
                    return Ok(Value::Null);
                }
                let loc = Value::object();
                if let Value::Object(o) = &loc {
                    let mut b = o.borrow_mut();
                    b.set("__glprog", Value::Number(f64::from(id.unwrap_or(0))));
                    b.set("__glname", Value::string(&name));
                }
                Ok(loc)
            }),
        );
    }
    // `uniform1f` … `uniform4fv`: the value a page sets on a location.
    for (name, width) in [
        ("uniform1f", 1),
        ("uniform2f", 2),
        ("uniform3f", 3),
        ("uniform4f", 4),
        ("uniform1i", 1),
    ] {
        let st = state.clone();
        o.set(
            name,
            native(move |_i, _t, a| {
                let Some((program, key)) = a.first().and_then(location) else {
                    return Ok(Value::Undefined);
                };
                let values: Vec<f32> = (0..width)
                    .map(|i| a.get(i + 1).map(|v| v.to_number() as f32).unwrap_or(0.0))
                    .collect();
                st.borrow_mut().uniforms.insert((program, key), values);
                Ok(Value::Undefined)
            }),
        );
    }
    for (name, _width) in [("uniform1fv", 1), ("uniform2fv", 2), ("uniform3fv", 3), ("uniform4fv", 4)] {
        let st = state.clone();
        o.set(
            name,
            native(move |_i, _t, a| {
                let Some((program, key)) = a.first().and_then(location) else {
                    return Ok(Value::Undefined);
                };
                match a.get(1).and_then(floats) {
                    Some(values) if !values.is_empty() => {
                        st.borrow_mut().uniforms.insert((program, key), values);
                    }
                    _ => st.borrow_mut().set_error(INVALID_VALUE),
                }
                Ok(Value::Undefined)
            }),
        );
    }

    // ---- buffers and attributes ----
    {
        let st = state.clone();
        o.set(
            "createBuffer",
            native(move |_i, _t, _a| {
                let mut s = st.borrow_mut();
                let id = s.alloc_id();
                s.buffers.insert(
                    id,
                    Buffer {
                        data: Vec::new(),
                        target: 0,
                    },
                );
                Ok(gl_object("WebGLBuffer", id))
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "bindBuffer",
            native(move |_i, _t, a| {
                let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let id = a.get(1).and_then(object_id);
                let mut s = st.borrow_mut();
                if target != ARRAY_BUFFER && target != ELEMENT_ARRAY_BUFFER {
                    s.set_error(INVALID_ENUM);
                    return Ok(Value::Undefined);
                }
                match target {
                    ARRAY_BUFFER => s.array_buffer = id,
                    _ => s.element_buffer = id,
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "bufferData",
            native(move |_i, _t, a| {
                let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let Some(data) = a.get(1).and_then(floats) else {
                    st.borrow_mut().set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                };
                let usage = a.get(2).map(|v| v.to_number() as u32).unwrap_or(STATIC_DRAW);
                let mut s = st.borrow_mut();
                if !matches!(usage, STATIC_DRAW | DYNAMIC_DRAW | STREAM_DRAW) {
                    s.set_error(INVALID_ENUM);
                    return Ok(Value::Undefined);
                }
                let id = match target {
                    ARRAY_BUFFER => s.array_buffer,
                    ELEMENT_ARRAY_BUFFER => s.element_buffer,
                    _ => {
                        s.set_error(INVALID_ENUM);
                        None
                    }
                };
                let Some(id) = id else {
                    s.set_error(INVALID_OPERATION);
                    return Ok(Value::Undefined);
                };
                if let Some(buffer) = s.buffers.get_mut(&id) {
                    buffer.data = data;
                    buffer.target = target;
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "vertexAttribPointer",
            native(move |_i, _t, a| {
                let index = a.first().map(|v| v.to_number() as i32).unwrap_or(-1);
                let size = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
                let kind = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
                let stride = a.get(4).map(|v| v.to_number() as i32).unwrap_or(0);
                let offset = a.get(5).map(|v| v.to_number() as i32).unwrap_or(0);
                let mut s = st.borrow_mut();
                if index < 0 || index as usize >= s.attrs.len() || !(1..=4).contains(&size) {
                    s.set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                }
                if kind != FLOAT {
                    // Only `FLOAT` is accepted: a short or byte attribute would
                    // need a conversion this subset does not carry.
                    s.set_error(INVALID_ENUM);
                    return Ok(Value::Undefined);
                }
                let buffer = s.array_buffer;
                s.attrs[index as usize] = Attr {
                    enabled: s.attrs[index as usize].enabled,
                    size,
                    buffer,
                    stride,
                    offset,
                };
                Ok(Value::Undefined)
            }),
        );
    }
    for name in ["enableVertexAttribArray", "disableVertexAttribArray"] {
        let st = state.clone();
        let on = name == "enableVertexAttribArray";
        o.set(
            name,
            native(move |_i, _t, a| {
                let index = a.first().map(|v| v.to_number() as i32).unwrap_or(-1);
                let mut s = st.borrow_mut();
                if index < 0 || index as usize >= s.attrs.len() {
                    s.set_error(INVALID_VALUE);
                } else {
                    s.attrs[index as usize].enabled = on;
                }
                Ok(Value::Undefined)
            }),
        );
    }

    // ---- drawing ----
    {
        let st = state.clone();
        o.set(
            "drawArrays",
            native(move |_i, _t, a| {
                let mode = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let first = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
                let count = a.get(2).map(|v| v.to_number() as i64).unwrap_or(0);
                draw::draw_arrays(&mut st.borrow_mut(), mode, first, count);
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "drawElements",
            native(move |_i, _t, a| {
                let mode = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let count = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
                let kind = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
                let offset = a.get(3).map(|v| v.to_number() as i64).unwrap_or(0);
                let mut s = st.borrow_mut();
                if kind != UNSIGNED_SHORT {
                    s.set_error(INVALID_ENUM);
                } else {
                    draw::draw_elements(&mut s, mode, count, offset);
                }
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "readPixels",
            native(move |_i, _t, a| {
                let x = a.first().map(|v| v.to_number() as i32).unwrap_or(0);
                let y = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
                let w = a.get(2).map(|v| v.to_number() as i32).unwrap_or(0);
                let h = a.get(3).map(|v| v.to_number() as i32).unwrap_or(0);
                let format = a.get(4).map(|v| v.to_number() as u32).unwrap_or(0);
                let kind = a.get(5).map(|v| v.to_number() as u32).unwrap_or(0);
                let Some(bytes) = draw::read_pixels(&mut st.borrow_mut(), x, y, w, h, format, kind)
                else {
                    return Ok(Value::Null);
                };
                // A page passes the array it wants filled; with no array the
                // pixels come back as the return value, which a test can read.
                if let Some(Value::Object(target)) = a.get(6) {
                    let mut b = target.borrow_mut();
                    if b.elements.len() >= bytes.len() {
                        for (i, byte) in bytes.iter().enumerate() {
                            b.elements[i] = Value::Number(f64::from(*byte));
                        }
                        return Ok(Value::Undefined);
                    }
                }
                Ok(Value::array(
                    bytes.iter().map(|b| Value::Number(f64::from(*b))).collect(),
                ))
            }),
        );
    }
}
