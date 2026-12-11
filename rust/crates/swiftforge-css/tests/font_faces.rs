//! An `@font-face` source is kept whole.
//!
//! A `data:` URL carries `;base64` before its comma. A declaration parser that
//! splits at every `;` cuts the source there, so the face can never load even
//! though the stylesheet looks correct.

use swiftforge_css::parse_stylesheet;

#[test]
fn a_data_url_source_keeps_the_semicolon_inside_the_url() {
    let sheet = parse_stylesheet(
        "@font-face { font-family: 'WebTest'; src: url(data:font/ttf;base64,AAAA); }",
    );
    let face = sheet.fonts.get("webtest").expect("the face is collected");
    assert_eq!(face.family, "WebTest");
    assert!(
        face.src.contains(";base64,AAAA"),
        "the whole data URL is the source: {:?}",
        face.src
    );
    assert!(
        face.src.trim_end().ends_with(')'),
        "the url() closes: {:?}",
        face.src
    );
}
