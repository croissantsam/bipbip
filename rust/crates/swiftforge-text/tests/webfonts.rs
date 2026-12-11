#![cfg(target_os = "macos")]
//! A face bound to a CSS family is the face that family measures with.
//!
//! The bytes are a real system TrueType file. Arial Black is much wider than
//! Helvetica, so the two widths must differ by a ratio no fallback produces by
//! accident, and the same spec must measure the same twice.

use std::fs;

use swiftforge_text::{bind_face, has_font_face, registered_face, CoreTextShaper, FontSpec, Shaper};

const FACE: &str = "/System/Library/Fonts/Supplemental/Arial Black.ttf";

#[test]
fn a_registered_face_is_used_for_its_family() {
    let bytes = fs::read(FACE).expect("a system TrueType face to serve as a web font");
    assert!(
        bind_face("WebFaceProbe", &bytes),
        "CoreText must accept the file"
    );
    assert!(has_font_face("WebFaceProbe"), "the family is now real");
    assert!(
        registered_face("WebFaceProbe").is_some(),
        "the family resolves to a PostScript name"
    );

    let shaper = CoreTextShaper::default();
    let text = "mmmmmmmmmm";
    let web = FontSpec {
        family: registered_face("WebFaceProbe").expect("a bound face"),
        weight: 400,
        italic: false,
    };
    let helvetica = FontSpec {
        family: "Helvetica".to_string(),
        weight: 400,
        italic: false,
    };
    let web_width = shaper.shape(text, 32.0, &web).width;
    let sys_width = shaper.shape(text, 32.0, &helvetica).width;
    assert!(
        web_width > sys_width * 1.05,
        "the loaded face is wider than Helvetica: {web_width} / {sys_width}"
    );
    assert_eq!(
        web_width,
        shaper.shape(text, 32.0, &web).width,
        "the same spec measures the same on a second call"
    );
}
