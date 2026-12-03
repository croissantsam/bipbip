//! CSS font properties, parsed the way the cascade hands them to layout.

use swiftforge_text::{parse_font_family, parse_font_style, parse_font_weight, FontSpec};

#[test]
fn the_first_family_wins_and_quotes_come_off() {
    assert_eq!(parse_font_family("\"Helvetica Neue\", Arial, sans-serif"), "Helvetica Neue");
    assert_eq!(parse_font_family("'Georgia', serif"), "Georgia");
    assert_eq!(parse_font_family("  Menlo,monospace  "), "Menlo");
    assert_eq!(parse_font_family(""), "");
    assert_eq!(parse_font_family("   "), "");
    assert_eq!(parse_font_family(", , Georgia"), "Georgia");
}

#[test]
fn generic_families_map_to_faces_that_exist_on_the_platform() {
    // The system keywords are the system UI font, which the shell draws with.
    assert_eq!(parse_font_family("sans-serif"), "");
    assert_eq!(parse_font_family("system-ui, sans-serif"), "");
    assert_eq!(parse_font_family("-apple-system"), "");
    assert_eq!(parse_font_family("serif"), "Times New Roman");
    assert_eq!(parse_font_family("monospace"), "Menlo");
    // A generic after an available family never applies: the first name wins.
    assert_eq!(parse_font_family("Georgia, serif"), "Georgia");
}

#[test]
fn weights_follow_the_css_keywords_and_numbers() {
    assert_eq!(parse_font_weight("normal"), 400);
    assert_eq!(parse_font_weight("bold"), 700);
    assert_eq!(parse_font_weight("700"), 700);
    assert_eq!(parse_font_weight(" 300 "), 300);
    // Out of range values are clamped rather than dropped, so a page cannot get
    // a weight the engine will not honour.
    assert_eq!(parse_font_weight("0"), 1);
    assert_eq!(parse_font_weight("5000"), 1000);
    assert_eq!(parse_font_weight("nonsense"), 400);
}

#[test]
fn italics_follow_font_style() {
    assert!(parse_font_style("italic"));
    assert!(parse_font_style("oblique"));
    assert!(parse_font_style("oblique 10deg"));
    assert!(!parse_font_style("normal"));
    assert!(!parse_font_style(""));
}

#[test]
fn the_default_spec_is_the_face_the_engine_had_before_fonts() {
    let font = FontSpec::default();
    assert!(font.is_default());
    assert_eq!(font.family, "");
    assert_eq!(font.weight, 400);
    assert!(!font.italic);
    assert!(!font.is_bold());
    assert_eq!(font.weight_trait(), 0.0);
    assert!((FontSpec { weight: 700, ..Default::default() }.weight_trait() - 0.4).abs() < 1e-6);
}
