//! A page records a pass, then submits it, and the pixels change at the submit.
//! Every fault a WebGPU implementation has to catch is a message rather than a
//! wrong frame.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_canvas::CanvasSurface;
use swiftforge_webgpu::{Attribute, Compare, DepthState, Device, Kind, PassDesc};

/// One triangle, one constant colour, one `vec3f` position per vertex.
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

/// A triangle over the lower half of an 8×8 surface: `(-1,-1)`, `(1,-1)`,
/// `(0,1)` in clip space, so the top corners stay clear.
const COVERING: [f32; 9] = [-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0];

fn target() -> Rc<RefCell<CanvasSurface>> {
    Rc::new(RefCell::new(CanvasSurface::new(8, 8)))
}

fn pixel(surface: &Rc<RefCell<CanvasSurface>>, x: usize, y: usize) -> [u8; 4] {
    let (_, _, _, pixels) = surface.borrow().snapshot();
    let i = (y * 8 + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn pipeline(device: &mut Device) -> u32 {
    device
        .create_pipeline(
            TRIANGLE,
            "vs",
            "fs",
            12,
            vec![Attribute::new(0, 0, Kind::Float3)],
            None,
            1,
        )
        .expect("the pipeline builds")
}

/// `getCurrentTexture().createView()`: the view a pass paints into.
fn view(device: &mut Device, surface: &Rc<RefCell<CanvasSurface>>) -> u32 {
    let texture = device.create_texture(surface.clone());
    device.create_view(texture).expect("the view builds")
}

#[test]
fn a_submitted_pass_paints_the_triangle() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    device.draw(pass, 0, 3, 1).expect("the draw is valid");
    device.end_pass(pass).expect("the pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");
    device.submit(&[commands]).expect("the submit paints");

    assert_eq!(pixel(&surface, 4, 4), [0, 0, 255, 255], "the middle is blue");
    assert_eq!(pixel(&surface, 0, 7), [0, 0, 255, 255], "the bottom left is inside");
    assert_eq!(pixel(&surface, 4, 0)[2], 0, "the top middle keeps the clear");
}

#[test]
fn recording_a_pass_changes_no_pixel_until_the_submit() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING);
    let surface = target();
    surface.borrow_mut().clear([1.0, 0.0, 0.0, 1.0]);
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 1.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    device.draw(pass, 0, 3, 1).expect("the draw is valid");
    device.end_pass(pass).expect("the pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");

    assert_eq!(
        pixel(&surface, 4, 4),
        [255, 0, 0, 255],
        "a recorded pass paints nothing"
    );
    device.submit(&[commands]).expect("the submit paints");
    assert_eq!(pixel(&surface, 4, 4), [0, 0, 255, 255], "the submit paints");
}

#[test]
fn a_draw_without_a_pipeline_is_an_error() {
    let mut device = Device::new();
    let buffer = device.create_buffer(&COVERING);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let message = device.draw(pass, 0, 3, 1).expect_err("a draw needs a pipeline");
    assert!(message.contains("pipeline"), "the message names it: {message}");
}

#[test]
fn a_vertex_buffer_too_short_for_the_draw_is_an_error() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING[..6]);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let message = device.draw(pass, 0, 3, 1).expect_err("the buffer cannot feed the draw");
    assert!(message.contains("floats"), "the message counts them: {message}");
}

#[test]
fn a_write_past_the_end_grows_the_buffer_before_the_submit() {
    // `queue.writeBuffer` writes a range; it never shrinks a buffer. A page
    // that filled too few floats when it recorded the draw is refused at the
    // draw, and a page that writes the rest before the submit gets its frame.
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING[..3]);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let message = device
        .draw(pass, 0, 3, 1)
        .expect_err("three floats cannot feed three `vec3f` vertices");
    assert!(message.contains("floats"), "the message counts them: {message}");
    assert_eq!(pixel(&surface, 4, 4)[2], 0, "nothing was painted");

    // The rest of the triangle arrives, so the same draw now passes.
    device.write_buffer(buffer, 0, &COVERING).expect("the write lands");
    device.draw(pass, 0, 3, 1).expect("the draw is valid now");
    device.end_pass(pass).expect("the pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");
    device.submit(&[commands]).expect("the submit paints");
    assert_eq!(pixel(&surface, 4, 4), [0, 0, 255, 255], "the whole triangle paints");
}

fn a_count_that_is_not_whole_triangles_is_an_error() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let message = device.draw(pass, 0, 2, 1).expect_err("two vertices are not a triangle list");
    assert!(message.contains("triangle-list"), "the message names it: {message}");
}

#[test]
fn an_encoder_with_an_open_pass_cannot_finish() {
    let mut device = Device::new();
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    let message = device.finish(encoder).expect_err("the pass is still open");
    assert!(message.contains("open render pass"), "the message names it: {message}");
    device.end_pass(pass).expect("the pass ends");
    device.finish(encoder).expect("the encoder finishes now");
}

#[test]
fn a_layout_that_cannot_feed_the_shader_is_an_error() {
    // The shader reads `vec3f`, the layout supplies `vec2f`: WebGPU refuses the
    // pipeline instead of reading two floats into three components.
    let mut device = Device::new();
    let message = device
        .create_pipeline(
            TRIANGLE,
            "vs",
            "fs",
            8,
            vec![Attribute::new(0, 0, Kind::Float2)],
            None,
            1,
        )
        .expect_err("the formats do not match");
    assert!(message.contains("vec3f"), "the message names the types: {message}");

    // An input with no attribute at all is refused too.
    let message = device
        .create_pipeline(TRIANGLE, "vs", "fs", 12, Vec::new(), None, 1)
        .expect_err("no attribute for @location(0)");
    assert!(
        message.contains("@location(0)"),
        "the message names the location: {message}"
    );
}

/// The triangle again, in red, so a depth test is visible as a colour.
const RED_TRIANGLE: &str = r#"
@vertex
fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return vec4f(p, 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 0.0, 1.0);
}
"#;

/// The same triangle at a depth of `z`.
fn at_depth(z: f32) -> [f32; 9] {
    [-1.0, -1.0, z, 1.0, -1.0, z, 0.0, 1.0, z]
}

#[test]
fn a_depth_test_keeps_the_fragment_that_is_nearer() {
    let mut device = Device::new();
    let near = device
        .create_pipeline(
            RED_TRIANGLE,
            "vs",
            "fs",
            12,
            vec![Attribute::new(0, 0, Kind::Float3)],
            Some(DepthState::new(true, Compare::Less)),
            1,
        )
        .expect("the near pipeline builds");
    let far = device
        .create_pipeline(
            TRIANGLE,
            "vs",
            "fs",
            12,
            vec![Attribute::new(0, 0, Kind::Float3)],
            Some(DepthState::new(true, Compare::Less)),
            1,
        )
        .expect("the far pipeline builds");
    let near_buffer = device.create_buffer(&at_depth(0.2));
    let far_buffer = device.create_buffer(&at_depth(0.9));
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: Some(1.0),
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, near).expect("the near pipeline is set");
    device.set_vertex_buffer(pass, near_buffer).expect("the buffer is set");
    device.draw(pass, 0, 3, 1).expect("the near triangle draws");
    device.set_pipeline(pass, far).expect("the far pipeline is set");
    device.set_vertex_buffer(pass, far_buffer).expect("the buffer is set");
    device.draw(pass, 0, 3, 1).expect("the far triangle draws");
    device.end_pass(pass).expect("the pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");
    device.submit(&[commands]).expect("the submit paints");

    // The far triangle is drawn last and loses the test, so red stays.
    assert_eq!(pixel(&surface, 4, 4), [255, 0, 0, 255], "the nearer red wins");
}

#[test]
fn draw_indexed_paints_the_triangle_the_indices_name() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    // Three vertices piled on one point paint nothing, then the real triangle.
    let mut vertices = Vec::new();
    vertices.extend_from_slice(&[0.5, 0.5, 0.0, 0.5, 0.5, 0.0, 0.5, 0.5, 0.0]);
    vertices.extend_from_slice(&COVERING);
    let buffer = device.create_buffer(&vertices);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let nothing = device.create_buffer(&[0.0, 1.0, 2.0]);
    device.set_index_buffer(pass, nothing).expect("the index buffer is set");
    device.draw_indexed(pass, 0, 3).expect("the degenerate triangle draws");
    device.end_pass(pass).expect("the pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");
    device.submit(&[commands]).expect("the submit paints");
    assert_eq!(pixel(&surface, 4, 4), [0, 0, 0, 255], "the indices named no visible vertex");

    // Now the indices name the real triangle.
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let real = device.create_buffer(&[3.0, 4.0, 5.0]);
    device.set_index_buffer(pass, real).expect("the index buffer is set");
    device.draw_indexed(pass, 0, 3).expect("the indexed triangle draws");
    device.end_pass(pass).expect("the pass ends");
    let commands = device.finish(encoder).expect("the encoder finishes");
    device.submit(&[commands]).expect("the submit paints");
    assert_eq!(pixel(&surface, 4, 4), [0, 0, 255, 255], "the indices named the visible triangle");
}

#[test]
fn an_index_buffer_that_names_a_missing_vertex_is_an_error() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let far = device.create_buffer(&[0.0, 1.0, 9.0]);
    device.set_index_buffer(pass, far).expect("the index buffer is set");
    let message = device
        .draw_indexed(pass, 0, 3)
        .expect_err("vertex 9 is not in the buffer");
    assert!(
        message.contains("vertex 9"),
        "the message names the vertex: {message}"
    );
}

/// The same triangle on the left, moved one whole clip unit per instance, so
/// `draw(count, instances)` paints a second copy on the right.
const STEPPED: &str = r#"
@vertex
fn vs(@location(0) p: vec3f, @builtin(instance_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(p + vec3f(f32(i) * 1.0, 0.0, 0.0), 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 1.0, 1.0);
}
"#;

/// A triangle along the left edge: `x` from -1 to -0.5 at the bottom, and a
/// point at the top left.
const LEFT: [f32; 9] = [-1.0, -1.0, 0.0, -0.5, -1.0, 0.0, -1.0, 0.9, 0.0];

#[test]
fn a_second_instance_paints_a_copy_the_shader_moved() {
    let mut device = Device::new();
    let pipeline = device
        .create_pipeline(
            STEPPED,
            "vs",
            "fs",
            12,
            vec![Attribute::new(0, 0, Kind::Float3)],
            None,
            1,
        )
        .expect("the stepped pipeline builds");
    let surface = target();
    let buffer = device.create_buffer(&LEFT);

    for instances in [1u32, 2] {
        let view = view(&mut device, &surface);
        let encoder = device.create_encoder();
        let pass = device
            .begin_render_pass(
                encoder,
                view,
                PassDesc {
                    clear: [0.0, 0.0, 0.0, 1.0],
                    clear_depth: None,
                },
            )
            .expect("the pass opens");
        device.set_pipeline(pass, pipeline).expect("the pipeline is set");
        device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
        device
            .draw(pass, 0, 3, instances)
            .expect("the draw is valid");
        device.end_pass(pass).expect("the pass ends");
        let commands = device.finish(encoder).expect("the encoder finishes");
        device.submit(&[commands]).expect("the submit paints");

        assert_eq!(pixel(&surface, 1, 6), [0, 0, 255, 255], "the first copy is on the left");
        if instances == 1 {
            assert_eq!(pixel(&surface, 5, 6), [0, 0, 0, 255], "one instance paints one copy");
        } else {
            assert_eq!(pixel(&surface, 5, 6), [0, 0, 255, 255], "the second copy is on the right");
        }
    }
}

#[test]
fn draw_with_no_instance_is_an_error() {
    let mut device = Device::new();
    let pipeline = pipeline(&mut device);
    let buffer = device.create_buffer(&COVERING);
    let surface = target();
    let view = view(&mut device, &surface);
    let encoder = device.create_encoder();
    let pass = device
        .begin_render_pass(
            encoder,
            view,
            PassDesc {
                clear: [0.0, 0.0, 0.0, 1.0],
                clear_depth: None,
            },
        )
        .expect("the pass opens");
    device.set_pipeline(pass, pipeline).expect("the pipeline is set");
    device.set_vertex_buffer(pass, buffer).expect("the buffer is set");
    let message = device.draw(pass, 0, 3, 0).expect_err("zero instances paint nothing");
    assert!(message.contains("instance"), "the message names it: {message}");
}
