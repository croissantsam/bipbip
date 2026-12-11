//! A WGSL source outside the subset is a compile error that names the
//! construct, never a draw that paints nothing.

use swiftforge_webgpu::wgsl;

#[test]
fn a_shader_outside_the_subset_is_refused_with_a_reason() {
    // `@compute` is carried now; a `let` in a body still is not.
    let bound = r#"
        @vertex
        fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
            let v = p;
            return vec4f(v, 1.0);
        }
    "#;
    let message = wgsl::parse(bound).expect_err("a `let` is not carried");
    assert!(message.contains("let v"), "message: {message}");

    let helper = r#"
        fn twice(v: f32) -> f32 { return v * 2.0; }
        @vertex
        fn vs() -> @builtin(position) vec4f {
            return vec4f(0.0, 0.0, 0.0, 1.0);
        }
    "#;
    let message = wgsl::parse(helper).expect_err("a helper function is not carried");
    assert!(message.contains("fn twice"), "message: {message}");

    let matrix = r#"
        @vertex
        fn vs(@location(0) m: mat4x4f) -> @builtin(position) vec4f {
            return vec4f(0.0, 0.0, 0.0, 1.0);
        }
    "#;
    let message = wgsl::parse(matrix).expect_err("a matrix input is not carried");
    assert!(message.contains("mat4x4f"), "message: {message}");

    let statement = r#"
        @fragment
        fn fs() -> @location(0) vec4f {
            let tint = vec4f(1.0, 0.0, 0.0, 1.0);
            return tint;
        }
    "#;
    let message = wgsl::parse(statement).expect_err("`let` is not carried");
    assert!(message.contains("return"), "message: {message}");
}

#[test]
fn a_constant_position_and_a_constant_colour_parse() {
    // A vertex entry point with no input: WebGPU allows it, and so does this.
    let code = r#"
        @vertex
        fn vs() -> @builtin(position) vec4f {
            return vec4f(0.0, 1.0, 0.0, 1.0);
        }
        @fragment
        fn fs() -> @location(0) vec4f {
            return vec4f(0.5, 0.25, 0.0, 1.0);
        }
    "#;
    let entries = wgsl::parse(code).expect("parses");
    assert_eq!(entries.len(), 2);
    assert!(entries[0].inputs.is_empty());
}

#[test]
fn a_position_must_be_a_vec3f_input_or_four_numbers() {
    let wrong_w = r#"
        @vertex
        fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
            return vec4f(p, 2.0);
        }
    "#;
    let message = wgsl::parse(wrong_w).expect_err("w must be 1.0");
    assert!(message.contains("1.0"), "message: {message}");

    let unknown = r#"
        @vertex
        fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
            return vec4f(q, 1.0);
        }
    "#;
    let message = wgsl::parse(unknown).expect_err("`q` is not an input");
    assert!(message.contains("`q`"), "message: {message}");
}
