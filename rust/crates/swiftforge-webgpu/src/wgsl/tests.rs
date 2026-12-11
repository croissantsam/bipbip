//! The parser's tests: one per form the subset reads.

use super::*;

#[test]
fn a_vertex_input_and_a_constant_colour_parse() {
    let code = r#"
        @vertex
        fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
            return vec4f(p, 1.0);
        }
        @fragment
        fn fs() -> @location(0) vec4f {
            return vec4f(0.25, 0.5, 0.75, 1.0);
        }
    "#;
    let entries = parse(code).expect("parses");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].inputs.len(), 1);
    assert_eq!(entries[0].inputs[0].kind, Kind::Float3);
    assert_eq!(entries[0].output, Output::Position(Position::FromInput(0)));
    assert_eq!(entries[1].output, Output::Colour([0.25, 0.5, 0.75, 1.0]));
}

#[test]
fn an_instance_index_steps_the_position() {
    let code = r#"
        @vertex
        fn vs(@location(0) p: vec3f, @builtin(instance_index) i: u32) -> @builtin(position) vec4f {
            return vec4f(p + vec3f(f32(i) * 0.5, 0.0, 0.0), 1.0);
        }
        @fragment
        fn fs() -> @location(0) vec4f {
            return vec4f(0.0, 0.0, 1.0, 1.0);
        }
    "#;
    let entries = parse(code).expect("parses");
    assert_eq!(entries[0].instance.as_deref(), Some("i"));
    assert_eq!(
        entries[0].output,
        Output::Position(Position::Stepped(
            0,
            [Step::PerInstance(0.5), Step::Fixed(0.0), Step::Fixed(0.0)]
        ))
    );
}

#[test]
fn a_varying_struct_and_a_texture_sample_parse() {
    let code = r#"
        @group(0) @binding(0) var tex: texture_2d<f32>;
        @group(0) @binding(1) var samp: sampler;

        struct V {
            @builtin(position) pos: vec4f,
            @location(0) uv: vec2f,
        }

        @vertex
        fn vs(@location(0) p: vec3f, @location(1) uv: vec2f) -> V {
            return V(vec4f(p, 1.0), uv);
        }

        @fragment
        fn fs(in: V) -> @location(0) vec4f {
            return textureSample(tex, samp, in.uv);
        }
    "#;
    let entries = parse(code).expect("parses");
    assert_eq!(entries[0].varying, Some(Varying::Input(1)));
    assert_eq!(entries[0].output, Output::Position(Position::FromInput(0)));
    assert_eq!(entries[1].output, Output::Sampled);
    assert_eq!(entries[1].samples(), Some(("tex", "samp")));
}

#[test]
fn a_sample_of_a_texture_the_shader_never_binds_is_refused() {
    let code = r#"
        @group(0) @binding(0) var tex: texture_2d<f32>;

        struct V {
            @builtin(position) pos: vec4f,
            @location(0) uv: vec2f,
        }

        @vertex
        fn vs(@location(0) p: vec3f, @location(1) uv: vec2f) -> V {
            return V(vec4f(p, 1.0), uv);
        }

        @fragment
        fn fs(in: V) -> @location(0) vec4f {
            return textureSample(other, samp, in.uv);
        }
    "#;
    let message = parse(code).expect_err("`other` is not bound");
    assert!(
        message.contains("`other` is not a `texture_2d<f32>`"),
        "the message names it: {message}"
    );
}

#[test]
fn a_step_that_names_no_instance_is_refused() {
    let code = r#"
        @vertex
        fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
            return vec4f(p + vec3f(f32(i) * 0.5, 0.0, 0.0), 1.0);
        }
        @fragment
        fn fs() -> @location(0) vec4f {
            return vec4f(0.0, 0.0, 1.0, 1.0);
        }
    "#;
    let message = parse(code).expect_err("`i` is not a parameter");
    assert!(
        message.contains("is not an input"),
        "the message names it: {message}"
    );
}

#[test]
fn a_compute_body_writes_the_slots_it_names() {
    let code = r#"
        @group(0) @binding(0) var<storage, read_write> data: array<f32>;

        @compute @workgroup_size(4)
        fn main(@builtin(global_invocation_id) id: vec3u) {
            data[0] = -1.0;
            data[id.x] = 0.5;
        }
    "#;
    let entries = parse(code).expect("parses");
    assert_eq!(entries[0].stage, Stage::Compute);
    assert_eq!(entries[0].workgroup, 4);
    assert_eq!(
        entries[0].output,
        Output::Writes(vec![
            Write {
                index: Index::Fixed(0),
                value: -1.0
            },
            Write {
                index: Index::Invocation,
                value: 0.5
            }
        ])
    );
}

#[test]
fn a_compute_body_that_writes_nothing_is_refused() {
    let code = r#"
        @group(0) @binding(0) var<storage, read_write> data: array<f32>;

        @compute @workgroup_size(1)
        fn main(@builtin(global_invocation_id) id: vec3u) {
        }
    "#;
    let message = parse(code).expect_err("an empty dispatch does nothing");
    assert!(
        message.contains("writes nothing"),
        "the message says it: {message}"
    );
}
