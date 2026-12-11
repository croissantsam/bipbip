//! Web fonts: register the faces a document's `@font-face` describes.
//!
//! The cascade must know whether a declared family is real before it computes
//! `font-family`, because an unloaded face is dropped and the next family takes
//! over (see `swiftforge-css/src/fonts.rs`). So a frame registers the document's
//! faces **before** it asks for styles.
//!
//! Only a `data:` source loads here. An `http(s)` font is a fetch with its own
//! CORS and cache rules, which the transport does not give a font yet; that
//! source stays unloaded, and the matrix says so.

use super::*;

impl InteractivePage {
    /// Register every face this sheet declares and this page has not handled.
    ///
    /// A face is attempted once per sheet: a file that fails to register will
    /// fail again, and decoding a megabyte of base64 every frame to learn the
    /// same answer is not a cost a frame may carry. A re-parsed sheet clears
    /// the set.
    pub(super) fn register_font_faces(&mut self, sheet: &swiftforge_css::Stylesheet) {
        for (key, face) in &sheet.fonts {
            if !self.loaded_fonts.insert(key.clone()) {
                continue;
            }
            let Some(src) = face_source(&face.src) else {
                continue;
            };
            if !src.starts_with("data:") {
                continue;
            }
            let Some(bytes) = crate::navigation::decode_data_url(&src) else {
                continue;
            };
            swiftforge_text::bind_face(&face.family, &bytes);
        }
    }
}

/// The first `url(…)` of a `src` descriptor, without its quotes.
///
/// The load job reads the same descriptor to fetch an `http(s)` file, so this
/// one rule serves both paths.
pub(crate) fn face_source(src: &str) -> Option<String> {
    let start = src.to_ascii_lowercase().find("url(")? + 4;
    let rest = &src[start..];
    let end = rest.find(')')?;
    let url = rest[..end]
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == ' ');
    if url.is_empty() {
        None
    } else {
        Some(url.to_string())
    }
}
