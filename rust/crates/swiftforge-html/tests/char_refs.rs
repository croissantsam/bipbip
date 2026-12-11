//! Character references decoded through the normal parse path.
//!
//! The tokenizer used to carry six names by hand, so a page that wrote
//! `&mdash;` showed the text "&mdash;" on screen. These tests pin the standard
//! name table, the numeric forms and the legacy names whose `;` is optional.

use swiftforge_html::parse;

fn text(html: &str) -> String {
    let doc = parse(html);
    doc.text_content(doc.root())
}

#[test]
fn a_named_reference_outside_the_old_set_decodes_to_its_character() {
    // Typographic, arrow and Greek names are common in authored pages; a
    // missing one is visible as literal entity text.
    assert_eq!(text("<p>&mdash; &rarr; &Omega; &hellip;</p>"), "— → Ω …");
}

#[test]
fn a_numeric_reference_decodes_a_supplementary_character() {
    // A code point above U+FFFF must become one real char: source that cannot
    // carry an emoji writes it as a numeric reference.
    assert_eq!(text("<p>&#x1F600; &#128512;</p>"), "😀 😀");
}

#[test]
fn a_legacy_name_without_a_semicolon_still_decodes() {
    // `&copy 2026` is valid in every browser: the standard keeps a legacy list
    // whose trailing `;` is optional.
    assert_eq!(text("<p>&copy 2026</p>"), "© 2026");
}

#[test]
fn a_numeric_reference_in_the_c1_range_uses_its_windows_1252_character() {
    // `&#150;` means an en dash, not a control code: the standard maps the C1
    // range through Windows-1252.
    assert_eq!(text("<p>&#150;</p>"), "–");
}
