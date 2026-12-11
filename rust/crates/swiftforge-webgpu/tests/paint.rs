//! A render pass paints a triangle into a drawing buffer, and every fault a
//! WebGPU implementation has to catch is a message rather than a wrong frame.

use swiftforge_canvas::CanvasSurface;
use swiftforge_webgpu::{Attribute, CommandEncoder, Kind, RenderPipeline};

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

fn pipeline() -> RenderPipeline {
    RenderPipeline::create(
        TRIANGLE,
        "vs",
        "fs",
        12,
        vec![Attribute::new(0, 0, Kind::Float3)],
    )
    .expect("the pipeline builds")
}

/// A triangle over the lower half of an 8×8 surface: `(-1,-1)`, `(1,-1)`,
/// `(0,1)` in clip space, so the top corners stay clear.
const COVERING: [f32; 9] = [-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0];

#[test]
fn a_triangle_paints_the_fragment_colour() {
    let pipeline = pipeline();
    let mut surface = CanvasSurface::new(8, 8);
    let encoder = CommandEncoder::new();
    let mut pass = encoder.begin_render_pass(&mut surface, [0.0, 0.0, 0.0, 1.0]);
    pass.set_pipeline(&pipeline);
    pass.set_vertex_buffer(&COVERING);
    pass.draw(0, 3);
    pass.end().expect("the pass paints");

    let (width, height, _, pixels) = surface.snapshot();
    assert_eq!((width, height), (8, 8));
    let at = |x: usize, y: usize| {
        let i = (y * 8 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(4, 4)[2], 255, "the middle of the triangle is blue");
    assert_eq!(at(0, 7)[2], 255, "the bottom left is inside the triangle");
    assert_eq!(at(4, 0)[2], 0, "the top middle is outside it, so the clear shows");
    assert_eq!(at(0, 0)[2], 0, "the top left is outside it too");
}

#[test]
fn a_pass_with_no_draw_is_the_clear_colour() {
    let pipeline = pipeline();
    let mut surface = CanvasSurface::new(4, 4);
    surface.clear([1.0, 0.0, 0.0, 1.0]);
    let encoder = CommandEncoder::new();
    let mut pass = encoder.begin_render_pass(&mut surface, [0.0, 1.0, 0.0, 1.0]);
    pass.set_pipeline(&pipeline);
    pass.end().expect("a clear-only pass succeeds");

    let (_, _, _, pixels) = surface.snapshot();
    assert_eq!(&pixels[0..4], &[0, 255, 0, 255], "the clear colour replaced the old red");
}

#[test]
fn a_pass_without_a_pipeline_is_an_error() {
    let mut surface = CanvasSurface::new(4, 4);
    let encoder = CommandEncoder::new();
    let mut pass = encoder.begin_render_pass(&mut surface, [0.0, 0.0, 0.0, 1.0]);
    pass.set_vertex_buffer(&COVERING);
    pass.draw(0, 3);
    let message = pass.end().expect_err("a pass needs a pipeline");
    assert!(
        message.contains("pipeline"),
        "the message names the fault: {message}"
    );
}

#[test]
fn a_vertex_buffer_too_short_for_the_draw_is_an_error() {
    let pipeline = pipeline();
    let mut surface = CanvasSurface::new(4, 4);
    let encoder = CommandEncoder::new();
    let mut pass = encoder.begin_render_pass(&mut surface, [0.0, 0.0, 0.0, 1.0]);
    pass.set_pipeline(&pipeline);
    pass.set_vertex_buffer(&COVERING[..6]);
    pass.draw(0, 3);
    let message = pass.end().expect_err("the buffer cannot feed the draw");
    assert!(
        message.contains("floats"),
        "the message says how many floats the draw reads: {message}"
    );
}

#[test]
fn a_count_that_is_not_whole_triangles_is_an_error() {
    let pipeline = pipeline();
    let mut surface = CanvasSurface::new(4, 4);
    let encoder = CommandEncoder::new();
    let mut pass = encoder.begin_render_pass(&mut surface, [0.0, 0.0, 0.0, 1.0]);
    pass.set_pipeline(&pipeline);
    pass.set_vertex_buffer(&COVERING);
    pass.draw(0, 2);
    let message = pass.end().expect_err("two vertices are not a triangle list");
    assert!(
        message.contains("triangle-list"),
        "the message names the topology: {message}"
    );
}

#[test]
fn a_layout_that_cannot_feed_the_shader_is_an_error() {
    // The shader reads `vec3f`, the layout supplies `vec2f`: WebGPU refuses the
    // pipeline instead of reading two floats into three components.
    let message = RenderPipeline::create(
        TRIANGLE,
        "vs",
        "fs",
        8,
        vec![Attribute::new(0, 0, Kind::Float2)],
    )
    .expect_err("the formats do not match");
    assert!(message.contains("vec3f"), "the message names the types: {message}");

    // An input with no attribute at all is refused too.
    let message = RenderPipeline::create(TRIANGLE, "vs", "fs", 12, Vec::new())
        .expect_err("no attribute for @location(0)");
    assert!(
        message.contains("@location(0)"),
        "the message names the location: {message}"
    );
}
