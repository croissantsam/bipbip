//! A compute dispatch writes its storage buffer, and a render pass reads what
//! it wrote. The buffer starts at zero, so the pixels prove the dispatch ran.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_canvas::CanvasSurface;
use swiftforge_webgpu::{Attribute, Device, Kind, PassDesc};

/// A compute body that writes one triangle into `data`.
const COMPUTE: &str = r#"
@group(0) @binding(0) var<storage, read_write> data: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    data[0] = -1.0;
    data[1] = -1.0;
    data[2] = 0.0;
    data[3] = 1.0;
    data[4] = -1.0;
    data[5] = 0.0;
    data[6] = 0.0;
    data[7] = 1.0;
    data[8] = 0.0;
}
"#;

/// The render pipeline that draws whatever the buffer holds.
const TRIANGLE: &str = r#"
@vertex
fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return vec4f(p, 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 1.0, 1.0);
}
"#;

fn target() -> Rc<RefCell<CanvasSurface>> {
    Rc::new(RefCell::new(CanvasSurface::new(8, 8)))
}

fn pixel(surface: &Rc<RefCell<CanvasSurface>>, x: usize, y: usize) -> [u8; 4] {
    let (_, _, _, pixels) = surface.borrow().snapshot();
    let i = (y * 8 + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

#[test]
fn a_dispatch_writes_the_slots_its_body_names() {
    let mut device = Device::new();
    let compute = device
        .create_compute_pipeline(COMPUTE, "main")
        .expect("the compute pipeline builds");
    let draw = device
        .create_pipeline(
            TRIANGLE,
            "vs",
            "fs",
            12,
            vec![Attribute::new(0, 0, Kind::Float3)],
            None,
            1,
        )
        .expect("the render pipeline builds");
    let surface = target();
    // A buffer of zeros: the pass paints nothing until the dispatch fills it.
    let buffer = device.create_buffer(&[0.0f32; 9]);
    let group = device
        .create_buffer_bind_group(buffer)
        .expect("the bind group builds");

    let texture = device.create_texture(surface.clone());
    let view = device.create_view(texture).expect("the view builds");
    let encoder = device.create_encoder();
    let compute_pass = device
        .begin_compute_pass(encoder)
        .expect("the compute pass opens");
    device
        .set_compute_pipeline(compute_pass, compute)
        .expect("the compute pipeline is set");
    device
        .set_compute_bind_group(compute_pass, group)
        .expect("the bind group is set");
    device
        .dispatch_workgroups(compute_pass, 1)
        .expect("the dispatch is recorded");
    device
        .end_compute_pass(compute_pass)
        .expect("the compute pass ends");
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the render pass opens");
    device.set_pipeline(pass, draw).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    device.draw(pass, 0, 3, 1).expect("the draw is valid");
    device.end_pass(pass).expect("the render pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");
    device.submit(&[commands]).expect("the submit runs both passes");

    assert_eq!(
        pixel(&surface, 4, 4),
        [0, 0, 255, 255],
        "the triangle came from the storage buffer the dispatch wrote"
    );
}

#[test]
fn a_dispatch_without_a_bind_group_is_an_error() {
    let mut device = Device::new();
    let compute = device
        .create_compute_pipeline(COMPUTE, "main")
        .expect("the compute pipeline builds");
    let encoder = device.create_encoder();
    let pass = device
        .begin_compute_pass(encoder)
        .expect("the compute pass opens");
    device
        .set_compute_pipeline(pass, compute)
        .expect("the compute pipeline is set");
    let message = device
        .dispatch_workgroups(pass, 1)
        .expect_err("no bind group, so nothing to write");
    assert!(
        message.contains("setBindGroup"),
        "the message names the call: {message}"
    );
}

#[test]
fn a_compute_pass_on_a_missing_encoder_is_an_error() {
    let mut device = Device::new();
    let message = device
        .begin_compute_pass(99)
        .expect_err("no encoder 99");
    assert!(message.contains("encoder"), "the message names it: {message}");
}
