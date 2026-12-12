//! `text-transform`: the case change layout applies to text before it shapes,
//! measures and paints it.
//!
//! The cascade already inherits the property; this module is the one reader, so
//! a run's width, its line breaks and its painted glyphs all use the new case.

use std::borrow::Cow;

use swiftforge_css::{ComputedStyle, Value};

/// The case change one text node's style asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

impl TextTransform {
    /// The transform a computed style asks for. `none`, an absent value and the
    /// values this engine cannot apply (`full-width`, `full-size-kana`) all leave
    /// the text as authored.
    pub(crate) fn from_style(style: &ComputedStyle) -> Self {
        match style.get("text-transform") {
            Some(Value::Ident(s)) | Some(Value::Raw(s)) => {
                match s.trim().to_ascii_lowercase().as_str() {
                    "uppercase" => Self::Uppercase,
                    "lowercase" => Self::Lowercase,
                    "capitalize" => Self::Capitalize,
                    _ => Self::None,
                }
            }
            _ => Self::None,
        }
    }

    /// `text` in the case this transform asks for. `capitalize` uppercases the
    /// first letter of every word and leaves the rest of the word as authored.
    pub(crate) fn apply(self, text: &str) -> Cow<'_, str> {
        match self {
            Self::None => Cow::Borrowed(text),
            Self::Uppercase => Cow::Owned(text.to_uppercase()),
            Self::Lowercase => Cow::Owned(text.to_lowercase()),
            Self::Capitalize => {
                let mut out = String::with_capacity(text.len());
                let mut at_word_start = true;
                for c in text.chars() {
                    if c.is_whitespace() {
                        out.push(c);
                        at_word_start = true;
                    } else if at_word_start && c.is_alphabetic() {
                        out.extend(c.to_uppercase());
                        at_word_start = false;
                    } else {
                        // Punctuation before a word's first letter keeps the
                        // word start open, as `(hello)` is capitalized as
                        // `(Hello)`.
                        out.push(c);
                    }
                }
                Cow::Owned(out)
            }
        }
    }
}
