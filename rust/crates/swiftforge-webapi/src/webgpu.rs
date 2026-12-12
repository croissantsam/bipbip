//! WebGPU for a page: `navigator.gpu`, `getContext("webgpu")`, and the
//! wrappers that reach the device `swiftforge-webgpu` owns.
//!
//! The device numbers every object, so a page keeps plain JS objects that carry
//! a `__gpuid`, the way a WebGL object carries `__glid`. The chain is the one a
//! page writes: `requestAdapter`, `requestDevice`, `configure`,
//! `getCurrentTexture().createView()`, `createShaderModule`,
//! `createRenderPipeline`, `createBuffer`, `queue.writeBuffer`, a command
//! encoder, a render pass, then `queue.submit`.
//!
//! The subset covers clear, triangles, indexed and instanced draws, a depth
//! test, `samples: 4`, sampled textures, error scopes and compute. A call
//! outside it fails with a `GPUValidationError` whose message names the fault,
//! and it never paints a wrong frame silently.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use std::cell::Cell;

use swiftforge_canvas::CanvasSurface;
use swiftforge_js::{Error, Function, Interpreter, Object, Result, Value};
use swiftforge_webgpu::{Compare, DepthState, PassDesc, Attribute, Device, Kind};

/// The device and the shader modules of one WebGPU context.
struct Gpu {
    device: Device,
    modules: HashMap<u32, String>,
    next_module: u32,
}

impl Gpu {
    fn new() -> Gpu {
        Gpu {
            device: Device::new(),
            modules: HashMap::new(),
            next_module: 0,
        }
    }

    fn module(&mut self, code: String) -> u32 {
        self.next_module += 1;
        self.modules.insert(self.next_module, code);
        self.next_module
    }
}

type Shared = Rc<RefCell<Gpu>>;

thread_local! {
    /// The devices a page created, numbered, so `configure` can find the one
    /// it is handed. A page has one device in practice.
    static DEVICES: RefCell<Vec<(u32, Shared)>> = RefCell::new(Vec::new());
    static NEXT_DEVICE: Cell<u32> = Cell::new(0);
}

/// Register a device and give it a number, which its wrapper carries.
fn register(shared: &Shared) -> u32 {
    NEXT_DEVICE.with(|next| {
        let id = next.get() + 1;
        next.set(id);
        DEVICES.with(|devices| devices.borrow_mut().push((id, shared.clone())));
        id
    })
}

/// The device a wrapper names, if the page created it.
fn lookup(id: u32) -> Option<Shared> {
    DEVICES.with(|devices| {
        devices
            .borrow()
            .iter()
            .find(|(other, _)| *other == id)
            .map(|(_, shared)| shared.clone())
    })
}

/// One native method, with the interpreter and its arguments.
fn method<F>(f: F) -> Value
where
    F: Fn(&mut dyn swiftforge_js::NativeHost, &[Value]) -> Result<Value> + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(move |it, _this, args| {
        f(it, &args)
    }))))
}

/// The device id a wrapper object carries.
fn id_of(v: &Value) -> Option<u32> {
    match v {
        Value::Object(o) => o
            .borrow()
            .get("__gpuid")
            .map(|v| v.to_number() as u32),
        _ => None,
    }
}

/// A named wrapper around one device id.
fn wrapper(class: &str, id: u32) -> Value {
    let o = Value::object();
    {
        let mut b = o.as_object().borrow_mut();
        b.class = class.to_string();
        b.set("__gpuid", Value::Number(f64::from(id)));
    }
    o
}

/// A validation failure, as the error a page can read.
fn invalid(message: impl Into<String>) -> Error {
    Error::new(format!("GPUValidationError: {}", message.into()))
}

/// The floats of a typed array or an array, which is what a vertex buffer is.
fn numbers(v: &Value) -> Option<Vec<f32>> {
    let Value::Object(o) = v else { return None };
    let b = o.borrow();
    if !b.elements.is_empty() {
        return Some(b.elements.iter().map(|e| e.to_number() as f32).collect());
    }
    let len = b.get("length").map(|v| v.to_number() as usize).unwrap_or(0);
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        out.push(b.get(&i.to_string()).map(|v| v.to_number() as f32).unwrap_or(0.0));
    }
    Some(out)
}

/// The string a property holds, or `""`.
fn text(v: &Value, name: &str) -> String {
    match v {
        Value::Object(o) => match o.borrow().get(name) {
            Some(v) => v.to_string(),
            None => String::new(),
        },
        _ => String::new(),
    }
}

/// Install `navigator.gpu` on `navigator`, and the usage constants a page reads
/// as globals.
pub(crate) fn install(navigator: &Value, global: &swiftforge_js::runtime::Env) {
    let usage = Value::object();
    {
        let mut u = usage.as_object().borrow_mut();
        u.set("VERTEX", Value::Number(32.0));
        u.set("INDEX", Value::Number(16.0));
        u.set("UNIFORM", Value::Number(64.0));
        u.set("COPY_DST", Value::Number(8.0));
        u.set("COPY_SRC", Value::Number(4.0));
        u.set("STORAGE", Value::Number(128.0));
    }
    global.borrow_mut().define("GPUBufferUsage".to_string(), usage);

    let gpu = Value::object();
    {
        let mut b = gpu.as_object().borrow_mut();
        b.set(
            "getPreferredCanvasFormat",
            method(|_it, _args| Ok(Value::string("bgra8unorm"))),
        );
        b.set("requestAdapter", method(|it, _args| {
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), adapter())?;
            Ok(Value::Promise(promise))
        }));
    }
    navigator.as_object().borrow_mut().set("gpu", gpu);
}

/// The adapter a page gets: one device to ask for, no optional feature.
fn adapter() -> Value {
    let shared: Shared = Rc::new(RefCell::new(Gpu::new()));
    let o = Value::object();
    let mut b = o.as_object().borrow_mut();
    b.set("features", Interpreter::set_new(Vec::new()));
    let limits = Value::object();
    {
        let mut l = limits.as_object().borrow_mut();
        l.set("maxVertexBuffers", Value::Number(8.0));
        l.set("maxVertexAttributes", Value::Number(16.0));
    }
    b.set("limits", limits);
    let device_state = shared.clone();
    b.set(
        "requestDevice",
        method(move |it, _args| {
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), device(&device_state))?;
            Ok(Value::Promise(promise))
        }),
    );
    drop(b);
    o
}

/// The device a page holds, with its queue.
fn device(shared: &Shared) -> Value {
    let o = Value::object();
    let mut b = o.as_object().borrow_mut();
    b.set("__device", Value::Number(f64::from(register(shared))));

    let create_module = shared.clone();
    b.set(
        "createShaderModule",
        method(move |_it, args| {
            let desc = args.first().cloned().unwrap_or(Value::Undefined);
            let code = text(&desc, "code");
            let id = create_module.borrow_mut().module(code);
            Ok(wrapper("GPUShaderModule", id))
        }),
    );

    let create_pipeline = shared.clone();
    b.set(
        "createRenderPipeline",
        method(move |_it, args| {
            let desc = args.first().cloned().unwrap_or(Value::Undefined);
            let built = build_pipeline(&create_pipeline, &desc);
            scoped(&create_pipeline, built)
        }),
    );

    // `pushErrorScope` and `popErrorScope`: the faults of the calls between
    // them, which a page reads back as an Error object.
    let push_state = shared.clone();
    b.set(
        "pushErrorScope",
        method(move |_it, args| {
            let filter = args
                .first()
                .map(|value| value.to_string())
                .unwrap_or_default();
            if !matches!(filter.as_str(), "validation" | "out-of-memory" | "internal") {
                return Err(invalid(format!(
                    "`pushErrorScope('{filter}')` is not `validation`, `out-of-memory` or `internal`"
                )));
            }
            push_state.borrow_mut().device.push_scope();
            Ok(Value::Undefined)
        }),
    );
    let pop_state = shared.clone();
    b.set(
        "popErrorScope",
        method(move |it, _args| {
            let promise = it.new_promise();
            let captured = pop_state.borrow_mut().device.pop_scope();
            let value = match captured {
                None => Value::Null,
                Some(message) => {
                    let error = Value::object();
                    {
                        let mut b = error.as_object().borrow_mut();
                        b.class = "GPUValidationError".to_string();
                        b.set("message", Value::String(message.into()));
                    }
                    error
                }
            };
            it.resolve_promise(promise.clone(), value)?;
            Ok(Value::Promise(promise))
        }),
    );

    let compute_state = shared.clone();
    b.set(
        "createComputePipeline",
        method(move |_it, args| {
            let desc = args.first().cloned().unwrap_or(Value::Undefined);
            let compute = match &desc {
                Value::Object(o) => o.borrow().get("compute").cloned(),
                _ => None,
            }
            .ok_or_else(|| invalid("`createComputePipeline` needs a `compute` stage"))?;
            let entry = text(&compute, "entryPoint");
            if entry.is_empty() {
                return Err(invalid("the `compute` stage needs an `entryPoint`"));
            }
            let module_id = match compute.as_object().borrow().get("module").and_then(|m| id_of(&m))
            {
                Some(id) => id,
                None => return Err(invalid("`compute.module` is not a shader module")),
            };
            let code = compute_state
                .borrow()
                .modules
                .get(&module_id)
                .cloned()
                .ok_or_else(|| invalid("the shader module is gone"))?;
            let built = compute_state
                .borrow_mut()
                .device
                .create_compute_pipeline(&code, &entry);
            let Some(id) = scoped_id(&compute_state, built)? else {
                return Ok(Value::Undefined);
            };
            Ok(wrapper("GPUComputePipeline", id))
        }),
    );

    let create_buffer = shared.clone();
    b.set(
        "createBuffer",
        method(move |_it, args| {
            let desc = args.first().cloned().unwrap_or(Value::Undefined);
            let size = match &desc {
                Value::Object(o) => o.borrow().get("size").map(|v| v.to_number() as usize),
                _ => None,
            }
            .ok_or_else(|| invalid("`createBuffer` needs a `size`"))?;
            let floats = size.div_ceil(4);
            let id = create_buffer
                .borrow_mut()
                .device
                .create_buffer(&vec![0.0f32; floats]);
            let buffer = wrapper("GPUBuffer", id);
            {
                let mut b = buffer.as_object().borrow_mut();
                b.set("size", Value::Number(size as f64));
                b.set("usage", Value::Number(0.0));
            }
            Ok(buffer)
        }),
    );

    let texture_state = shared.clone();
    b.set(
        "createTexture",
        method(move |_it, args| {
            let desc = args.first().cloned().unwrap_or(Value::Undefined);
            let size = match &desc {
                Value::Object(o) => o.borrow().get("size").cloned(),
                _ => None,
            }
            .ok_or_else(|| invalid("`createTexture` needs a `size`"))?;
            let width = size
                .as_object()
                .borrow()
                .get("width")
                .map(|v| v.to_number() as u32)
                .unwrap_or(0);
            let height = size
                .as_object()
                .borrow()
                .get("height")
                .map(|v| v.to_number() as u32)
                .unwrap_or(0);
            let format = text(&desc, "format");
            if !format.is_empty() && format != "rgba8unorm" {
                return Err(invalid(format!(
                    "this subset writes `rgba8unorm` textures; `{format}` is refused"
                )));
            }
            let id = texture_state
                .borrow_mut()
                .device
                .create_image_texture(width, height)
                .map_err(invalid)?;
            let texture = wrapper("GPUTexture", id);
            let view_state = texture_state.clone();
            texture.as_object().borrow_mut().set(
                "createView",
                method(move |_it, _args| {
                    let view = view_state
                        .borrow_mut()
                        .device
                        .create_view(id)
                        .map_err(invalid)?;
                    Ok(wrapper("GPUTextureView", view))
                }),
            );
            Ok(texture)
        }),
    );

    // The sampler is nearest, with clamped edges, so it carries no state.
    b.set(
        "createSampler",
        method(|_it, _args| Ok(wrapper("GPUSampler", 0))),
    );

    let group_state = shared.clone();
    b.set(
        "createBindGroup",
        method(move |_it, args| {
            let desc = args.first().cloned().unwrap_or(Value::Undefined);
            let entries = match &desc {
                Value::Object(o) => o.borrow().get("entries").cloned(),
                _ => None,
            }
            .ok_or_else(|| invalid("`createBindGroup` needs `entries`"))?;
            let first = match &entries {
                Value::Object(list) => list.borrow().elements.first().cloned(),
                _ => None,
            }
            .ok_or_else(|| invalid("this subset reads binding 0: the texture view"))?;
            // Binding 0 is a texture view for `textureSample`, or a storage
            // buffer for a compute body.
            let (id, is_buffer) = match &first {
                Value::Object(entry) => {
                    let entry = entry.borrow();
                    let resource = entry.get("resource").cloned();
                    let class = match &resource {
                        Some(Value::Object(r)) => r.borrow().class.clone(),
                        _ => String::new(),
                    };
                    match resource.as_ref().and_then(id_of) {
                        Some(id) => (id, class == "GPUBuffer"),
                        None => (0, false),
                    }
                }
                _ => (0, false),
            };
            if id == 0 {
                return Err(invalid("`entries[0].resource` is not a texture view or a buffer"));
            }
            let built = if is_buffer {
                group_state
                    .borrow_mut()
                    .device
                    .create_buffer_bind_group(id)
            } else {
                group_state.borrow_mut().device.create_bind_group(id)
            };
            let Some(group) = scoped_id(&group_state, built)? else {
                return Ok(Value::Undefined);
            };
            Ok(wrapper("GPUBindGroup", group))
        }),
    );

    let encoder_state = shared.clone();
    b.set(
        "createCommandEncoder",
        method(move |_it, _args| {
            let id = encoder_state.borrow_mut().device.create_encoder();
            Ok(encoder(&encoder_state, id))
        }),
    );

    b.set("queue", queue(shared));
    drop(b);
    o
}

/// `device.queue`: the writes and the submit that paints.
fn queue(shared: &Shared) -> Value {
    let q = Value::object();
    let mut b = q.as_object().borrow_mut();
    let write_state = shared.clone();
    b.set(
        "writeBuffer",
        method(move |_it, args| {
            let Some(buffer) = args.first().and_then(id_of) else {
                return Err(invalid("`writeBuffer` needs a buffer"));
            };
            let offset = args.get(1).map(|v| v.to_number() as usize).unwrap_or(0) / 4;
            let Some(values) = args.get(2).and_then(numbers) else {
                return Err(invalid("`writeBuffer` needs an array or a typed array"));
            };
            let written = write_state
                .borrow_mut()
                .device
                .write_buffer(buffer, offset, &values);
            guard(&write_state, written)
        }),
    );
    let texture_write = shared.clone();
    b.set(
        "writeTexture",
        method(move |_it, args| {
            let Some(texture) = args.first().and_then(id_of) else {
                return Err(invalid("`writeTexture` needs a texture"));
            };
            let Some(pixels) = args.get(1).and_then(numbers) else {
                return Err(invalid("`writeTexture` needs a `Float32Array` of rgba8"));
            };
            let size = args.get(3).cloned().unwrap_or(Value::Undefined);
            let width = match &size {
                Value::Object(o) => o
                    .borrow()
                    .get("width")
                    .map(|v| v.to_number() as u32)
                    .unwrap_or(0),
                _ => 0,
            };
            let height = match &size {
                Value::Object(o) => o
                    .borrow()
                    .get("height")
                    .map(|v| v.to_number() as u32)
                    .unwrap_or(0),
                _ => 0,
            };
            // `bytesPerRow` is the stride between rows: a page that pads a row
            // gets the texels it meant, and the padding is dropped.
            let bytes_per_row = args.get(2).map(|layout| layout.clone()).and_then(|layout| {
                layout
                    .as_object()
                    .borrow()
                    .get("bytesPerRow")
                    .map(|v| v.to_number() as usize)
            });
            let bytes: Vec<u8> = pixels
                .iter()
                .map(|value| value.round().clamp(0.0, 255.0) as u8)
                .collect();
            let row = width as usize * 4;
            let stride = bytes_per_row.unwrap_or(row);
            if stride < row {
                return Err(invalid(format!(
                    "`bytesPerRow: {stride}` cannot hold a row of {row} bytes"
                )));
            }
            let mut packed = Vec::with_capacity(row * height as usize);
            for y in 0..height as usize {
                let start = y * stride;
                let end = start + row;
                if bytes.len() < end {
                    return Err(invalid(format!(
                        "the write hands {} bytes and `bytesPerRow: {stride}` needs {end}",
                        bytes.len()
                    )));
                }
                packed.extend_from_slice(&bytes[start..end]);
            }
            let written = texture_write
                .borrow_mut()
                .device
                .write_texture(texture, width, height, &packed);
            guard(&texture_write, written)
        }),
    );
    let submit_state = shared.clone();
    b.set(
        "submit",
        method(move |_it, args| {
            let Some(Value::Object(list)) = args.first() else {
                return Err(invalid("`submit` needs an array of command buffers"));
            };
            let ids: Vec<u32> = list.borrow().elements.iter().filter_map(id_of).collect();
            let submitted = submit_state.borrow_mut().device.submit(&ids);
            guard(&submit_state, submitted)
        }),
    );
    drop(b);
    q
}

/// A call that failed: the fault goes to the open scope, which makes the call
/// return `undefined`; with no scope open it throws, as WebGPU does.
fn scoped(shared: &Shared, result: Result<Value>) -> Result<Value> {
    let message = match &result {
        Ok(_) => return result,
        Err(error) => error.message.clone(),
    };
    let mut gpu = shared.borrow_mut();
    gpu.device.capture(&message);
    let open = gpu.device.scope_open();
    drop(gpu);
    if open {
        Ok(Value::Undefined)
    } else {
        result
    }
}

/// A call with no result that failed: the fault goes to the open scope, which
/// makes the call answer `undefined`; with no scope open it throws.
fn guard(shared: &Shared, result: std::result::Result<(), String>) -> Result<Value> {
    let message = match result {
        Ok(()) => return Ok(Value::Undefined),
        Err(message) => message,
    };
    let mut gpu = shared.borrow_mut();
    gpu.device.capture(&message);
    let open = gpu.device.scope_open();
    drop(gpu);
    if open {
        Ok(Value::Undefined)
    } else {
        Err(invalid(message))
    }
}

/// The same, for a call that hands back an id.
fn scoped_id<T>(
    shared: &Shared,
    result: std::result::Result<T, String>,
) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(message) => {
            let mut gpu = shared.borrow_mut();
            gpu.device.capture(&message);
            let open = gpu.device.scope_open();
            drop(gpu);
            if open {
                Ok(None)
            } else {
                Err(invalid(message))
            }
        }
    }
}

/// Build a pipeline from a JS descriptor and a WGSL module.
fn build_pipeline(shared: &Shared, desc: &Value) -> Result<Value> {
    let Value::Object(o) = desc else {
        return Err(invalid("`createRenderPipeline` needs a descriptor"));
    };
    let d = o.borrow();
    let stage = |name: &str| d.get(name).cloned().unwrap_or(Value::Undefined);
    let vertex = stage("vertex");
    let fragment = stage("fragment");
    let vertex_entry = text(&vertex, "entryPoint");
    let fragment_entry = text(&fragment, "entryPoint");
    let module_id = match vertex.as_object().borrow().get("module").and_then(|m| id_of(&m)) {
        Some(id) => id,
        None => return Err(invalid("`vertex.module` is not a shader module")),
    };
    let code = shared
        .borrow()
        .modules
        .get(&module_id)
        .cloned()
        .ok_or_else(|| invalid("the shader module is gone"))?;
    // One vertex buffer: its stride, and the attributes the shader reads.
    let layout = vertex
        .as_object()
        .borrow()
        .get("buffers")
        .and_then(|b| match b {
            Value::Object(list) => list.borrow().elements.first().cloned(),
            _ => None,
        })
        .unwrap_or(Value::Undefined);
    let stride = match &layout {
        Value::Object(l) => l.borrow().get("arrayStride").map(|v| v.to_number() as u32),
        _ => None,
    }
    .unwrap_or(0);
    let mut attributes: Vec<Attribute> = Vec::new();
    if let Value::Object(l) = &layout {
        if let Some(Value::Object(list)) = l.borrow().get("attributes") {
            for a in list.borrow().elements.iter() {
                let Value::Object(a) = a else { continue };
                let a = a.borrow();
                let location = a.get("shaderLocation").map(|v| v.to_number() as u32).unwrap_or(0);
                let offset = a.get("offset").map(|v| v.to_number() as u32).unwrap_or(0);
                let format = match a.get("format") {
                    Some(v) => v.to_string(),
                    None => String::new(),
                };
                let kind = match format.as_str() {
                    "float32x2" => Kind::Float2,
                    "float32x3" => Kind::Float3,
                    other => {
                        return Err(invalid(format!(
                            "this subset reads `float32x2` and `float32x3`; `{other}` is refused"
                        )))
                    }
                };
                attributes.push(Attribute::new(location, offset, kind));
            }
        }
    }
    // `depthStencil` turns the depth test on; `multisample.count: 4` turns the
    // rasterizer's coverage anti-aliasing on.
    let depth = match d.get("depthStencil") {
        Some(Value::Object(ds)) => {
            let ds = ds.borrow();
            let compare = match ds.get("depthCompare") {
                Some(value) => Compare::from_name(&value.to_string()).map_err(invalid)?,
                None => Compare::Less,
            };
            let write = match ds.get("depthWriteEnabled") {
                Some(Value::Bool(write)) => *write,
                Some(Value::Number(number)) => *number != 0.0,
                _ => true,
            };
            Some(DepthState::new(write, compare))
        }
        _ => None,
    };
    let samples = match d.get("multisample") {
        Some(Value::Object(ms)) => ms
            .borrow()
            .get("count")
            .map(|v| v.to_number() as u32)
            .unwrap_or(1),
        _ => 1,
    };
    let id = shared
        .borrow_mut()
        .device
        .create_pipeline(
            &code,
            &vertex_entry,
            &fragment_entry,
            stride,
            attributes,
            depth,
            samples,
        )
        .map_err(invalid)?;
    Ok(wrapper("GPURenderPipeline", id))
}

/// A command encoder: one pass, then `finish`.
fn encoder(shared: &Shared, id: u32) -> Value {
    let o = wrapper("GPUCommandEncoder", id);
    {
        let mut b = o.as_object().borrow_mut();
        let begin_state = shared.clone();
        b.set(
            "beginRenderPass",
            method(move |_it, args| {
                let desc = args.first().cloned().unwrap_or(Value::Undefined);
                let attachment = match &desc {
                    Value::Object(d) => d
                        .borrow()
                        .get("colorAttachments")
                        .and_then(|list| match list {
                            Value::Object(l) => l.borrow().elements.first().cloned(),
                            _ => None,
                        }),
                    _ => None,
                }
                .ok_or_else(|| invalid("`beginRenderPass` needs one colour attachment"))?;
                let load = text(&attachment, "loadOp");
                if load != "clear" {
                    return Err(invalid(format!(
                        "this subset loads with `clear`; `{load}` is refused"
                    )));
                }
                let view = attachment
                    .as_object()
                    .borrow()
                    .get("view")
                    .and_then(|v| id_of(&v))
                    .ok_or_else(|| invalid("the colour attachment needs a `view`"))?;
                let clear = match attachment.as_object().borrow().get("clearValue") {
                    Some(value) => [
                        text_f32(&value, "r"),
                        text_f32(&value, "g"),
                        text_f32(&value, "b"),
                        text_f32(&value, "a"),
                    ],
                    None => [0.0, 0.0, 0.0, 1.0],
                };
                // Held by value: the descriptor's borrow ends with this line.
                let depth_attachment = match &desc {
                    Value::Object(d) => d.borrow().get("depthStencilAttachment").cloned(),
                    _ => None,
                };
                // A depth attachment clears depth, which is what makes the
                // depth test repeat the same result frame after frame.
                let clear_depth = match depth_attachment {
                    Some(Value::Object(cell)) => {
                        let attachment = cell.borrow();
                        let loads_clear = matches!(
                            attachment.get("depthLoadOp"),
                            Some(Value::String(op)) if op.as_ref() == "clear"
                        );
                        if !loads_clear {
                            return Err(invalid(
                                "this subset clears depth; `depthLoadOp` must be `clear`",
                            ));
                        }
                        match attachment.get("depthClearValue") {
                            Some(Value::Number(value)) => Some(*value as f32),
                            _ => Some(1.0),
                        }
                    }
                    _ => None,
                };
                let opened = begin_state.borrow_mut().device.begin_render_pass(
                    id,
                    view,
                    PassDesc {
                        clear,
                        clear_depth,
                    },
                );
                let Some(pass) = scoped_id(&begin_state, opened)? else {
                    return Ok(Value::Undefined);
                };
                Ok(pass_object(&begin_state, pass))
            }),
        );
        let compute_begin = shared.clone();
        b.set(
            "beginComputePass",
            method(move |_it, _args| {
                let opened = compute_begin.borrow_mut().device.begin_compute_pass(id);
                let Some(pass) = scoped_id(&compute_begin, opened)? else {
                    return Ok(Value::Undefined);
                };
                Ok(compute_pass(&compute_begin, pass))
            }),
        );
        let finish_state = shared.clone();
        b.set(
            "finish",
            method(move |_it, _args| {
                let finished = finish_state.borrow_mut().device.finish(id);
                let Some(id) = scoped_id(&finish_state, finished)? else {
                    return Ok(Value::Undefined);
                };
                Ok(wrapper("GPUCommandBuffer", id))
            }),
        );
    }
    o
}

/// One channel of a clear value.
fn text_f32(v: &Value, name: &str) -> f32 {
    match v {
        Value::Object(o) => o
            .borrow()
            .get(name)
            .map(|v| v.to_number() as f32)
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

mod pass;

use pass::{compute_pass, pass_object};

/// `canvas.getContext("webgpu")`: the canvas context a page configures and
/// whose current texture a pass paints.
pub(crate) fn context(surface: Rc<RefCell<CanvasSurface>>) -> Value {
    // `configure` hands the context the device the page made; until then it has
    // none, and `getCurrentTexture` refuses rather than guessing.
    let configured: Rc<RefCell<Option<Shared>>> = Rc::new(RefCell::new(None));
    let o = Value::object();
    {
        let mut b = o.as_object().borrow_mut();
        b.class = "GPUCanvasContext".to_string();
        b.set("__glkind", Value::Number(3.0));
        let configure_state = configured.clone();
        b.set(
            "configure",
            method(move |_it, args| {
                let desc = args.first().cloned().unwrap_or(Value::Undefined);
                // The device wrapper carries the number `register` gave it.
                let number = match &desc {
                    Value::Object(d) => match d.borrow().get("device") {
                        Some(Value::Object(device)) => device
                            .borrow()
                            .get("__device")
                            .map(|v| v.to_number() as u32),
                        _ => None,
                    },
                    _ => None,
                };
                let Some(shared) = number.and_then(lookup) else {
                    return Err(invalid("`configure` needs the device a page created"));
                };
                *configure_state.borrow_mut() = Some(shared);
                Ok(Value::Undefined)
            }),
        );
        let width = surface.borrow().width();
        let height = surface.borrow().height();
        let texture_configured = configured.clone();
        b.set(
            "getCurrentTexture",
            method(move |_it, _args| {
                let configured_now = texture_configured.borrow().clone();
                let Some(texture_state) = configured_now else {
                    return Err(Error::new(
                        "InvalidStateError: call `configure` before `getCurrentTexture`",
                    ));
                };
                let id = texture_state
                    .borrow_mut()
                    .device
                    .create_texture(surface.clone());
                let texture = wrapper("GPUTexture", id);
                {
                    let mut t = texture.as_object().borrow_mut();
                    t.set("width", Value::Number(f64::from(width)));
                    t.set("height", Value::Number(f64::from(height)));
                }
                let view_state = texture_state.clone();
                texture.as_object().borrow_mut().set(
                    "createView",
                    method(move |_it, _args| {
                        let view = view_state
                            .borrow_mut()
                            .device
                            .create_view(id)
                            .map_err(invalid)?;
                        Ok(wrapper("GPUTextureView", view))
                    }),
                );
                Ok(texture)
            }),
        );
    }
    o
}
