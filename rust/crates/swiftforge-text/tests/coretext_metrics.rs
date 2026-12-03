#![cfg(target_os = "macos")]
//! The engine's text metrics are the metrics on screen.
//!
//! The shell draws every text run as a CoreText line built from the system UI
//! font. These tests build that same line here — independently of the shaper's
//! own code, through the OS API directly — and require the shaper to agree: the
//! width layout believes, the ascent it uses for the baseline, and the advance
//! of every character must be the ones the text system produces.

use std::ffi::c_void;
use std::ptr;

use swiftforge_text::{BuiltInShaper, CoreTextShaper, ShapedText, Shaper, FontSpec};

type CGFloat = f64;
type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAttributedStringRef = *const c_void;
type CTFontRef = *const c_void;
type CTLineRef = *const c_void;
type CFIndex = isize;

#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "CoreText", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCharacters(
        alloc: *const c_void,
        chars: *const u16,
        num_chars: CFIndex,
    ) -> CFStringRef;
    fn CFAttributedStringCreate(
        alloc: *const c_void,
        string: CFStringRef,
        attributes: CFDictionaryRef,
    ) -> CFAttributedStringRef;
    fn CFDictionaryCreate(
        alloc: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFRelease(cf: CFTypeRef);

    static kCTFontAttributeName: CFStringRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;

    fn CTFontCreateUIFontForLanguage(ui_type: u32, size: CGFloat, language: CFStringRef)
        -> CTFontRef;
    fn CTLineCreateWithAttributedString(string: CFAttributedStringRef) -> CTLineRef;
    fn CTLineGetTypographicBounds(
        line: CTLineRef,
        ascent: *mut CGFloat,
        descent: *mut CGFloat,
        leading: *mut CGFloat,
    ) -> CGFloat;
    fn CTLineGetOffsetForStringIndex(line: CTLineRef, index: CFIndex, secondary: *mut CGFloat)
        -> CGFloat;
}

/// What the shell draws: a CoreText line in the system UI font.
struct Drawn {
    width: f64,
    ascent: f64,
    descent: f64,
    /// Advance of every `char`, in UTF-16 index space, as CoreText places them.
    advances: Vec<f64>,
}

fn draw(text: &str, size: f32) -> Drawn {
    unsafe {
        let font = CTFontCreateUIFontForLanguage(2, size as CGFloat, ptr::null());
        assert!(!font.is_null(), "the system UI font must exist");
        let units: Vec<u16> = text.encode_utf16().collect();
        let string =
            CFStringCreateWithCharacters(ptr::null(), units.as_ptr(), units.len() as CFIndex);
        let keys = [kCTFontAttributeName];
        let values = [font];
        let attributes = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr() as *const *const c_void,
            values.as_ptr() as *const *const c_void,
            1,
            &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
        );
        let attributed = CFAttributedStringCreate(ptr::null(), string, attributes);
        let line = CTLineCreateWithAttributedString(attributed);
        assert!(!line.is_null(), "a text line must be creatable");

        let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
        let width = CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading);
        let mut advances = Vec::new();
        let mut index: CFIndex = 0;
        for ch in text.chars() {
            let before = CTLineGetOffsetForStringIndex(line, index, ptr::null_mut());
            index += ch.len_utf16() as CFIndex;
            let after = CTLineGetOffsetForStringIndex(line, index, ptr::null_mut());
            advances.push(after - before);
        }
        CFRelease(line);
        CFRelease(attributed);
        CFRelease(attributes);
        CFRelease(string);
        CFRelease(font);
        Drawn {
            width,
            ascent,
            descent,
            advances,
        }
    }
}

fn assert_matches_drawn(shaped: &ShapedText, drawn: &Drawn, text: &str, size: f32) {
    assert!(
        (shaped.width as f64 - drawn.width).abs() < 0.01,
        "{text:?} at {size}: computed width {} but drawn width {}",
        shaped.width,
        drawn.width
    );
    assert!(
        (shaped.ascent as f64 - drawn.ascent).abs() < 0.01,
        "{text:?} at {size}: computed ascent {} but drawn ascent {}",
        shaped.ascent,
        drawn.ascent
    );
    assert!(
        (shaped.descent as f64 - drawn.descent).abs() < 0.01,
        "{text:?} at {size}: computed descent {} but drawn descent {}",
        shaped.descent,
        drawn.descent
    );
    assert_eq!(
        shaped.advances.len(),
        text.chars().count(),
        "{text:?}: one advance per character"
    );
    for (i, (computed, drawn)) in shaped.advances.iter().zip(&drawn.advances).enumerate() {
        assert!(
            (*computed as f64 - drawn).abs() < 0.01,
            "{text:?} at {size}: character {i} advances by {computed} but is drawn at {drawn}"
        );
    }
}

#[test]
fn the_shaper_measures_what_coretext_draws() {
    let shaper = CoreTextShaper::default();
    let texts = [
        "Hello, world",
        "AVATAR To Wa",
        "iiiiWWWW",
        "un café — naïve",
        "Привет, мир",
        "日本語のテキスト",
        "👩🏽‍🚀 orbit",
        "a b  c",
    ];
    for size in [12.0f32, 16.0, 32.0] {
        for text in texts {
            assert_matches_drawn(&shaper.shape(text, size, &FontSpec::default()), &draw(text, size), text, size);
        }
    }
}

/// Glyphs the primary font does not have come from a fallback font, and their
/// advances are the fallback's: a character-count estimate would be far off.
#[test]
fn a_fallback_glyph_is_measured_at_its_real_advance() {
    let shaper = CoreTextShaper::default();
    let naive = BuiltInShaper::default();
    let text = "日本語";
    let size = 16.0;

    let shaped = shaper.shape(text, size, &FontSpec::default());
    assert_matches_drawn(&shaped, &draw(text, size), text, size);
    assert!(
        shaped.advances.iter().all(|advance| *advance > 0.0),
        "every fallback glyph must have an advance: {:?}",
        shaped.advances
    );
    assert!(
        shaped.width > naive.shape(text, size, &FontSpec::default()).width * 1.5,
        "CJK glyphs are about one em wide, not half an em: computed {} vs estimate {}",
        shaped.width,
        naive.shape(text, size, &FontSpec::default()).width
    );
}

/// Real metrics follow the glyphs, not the character count: eight `W`s are much
/// wider than eight `i`s, which the old fixed advance could not express.
#[test]
fn width_follows_glyphs_not_character_count() {
    let shaper = CoreTextShaper::default();
    let naive = BuiltInShaper::default();
    let narrow = shaper.shape("iiiiiiii", 16.0, &FontSpec::default());
    let wide = shaper.shape("WWWWWWWW", 16.0, &FontSpec::default());

    assert!(
        wide.width > narrow.width * 2.0,
        "eight Ws ({}) must be far wider than eight is ({})",
        wide.width,
        narrow.width
    );
    assert_eq!(
        naive.shape("iiiiiiii", 16.0, &FontSpec::default()).width,
        naive.shape("WWWWWWWW", 16.0, &FontSpec::default()).width,
        "the built-in shaper is the estimate being replaced"
    );
}

/// A space has an advance, wherever it sits — and the same advance in the middle
/// of a line as at its end, because CoreText measures the line, not the words.
#[test]
fn spaces_are_measured_like_any_other_glyph() {
    let shaper = CoreTextShaper::default();
    let with_space = shaper.shape("a b", 16.0, &FontSpec::default());
    let without = shaper.shape("ab", 16.0, &FontSpec::default());
    let space = with_space.width - without.width;
    assert!(
        space > 1.0,
        "the space must widen the line: {} vs {}",
        with_space.width,
        without.width
    );
    let trailing = shaper.shape("ab ", 16.0, &FontSpec::default());
    assert!(
        (trailing.width - without.width - space).abs() < 0.01,
        "a trailing space advances as far as one inside the line: {} vs {}",
        trailing.width - without.width,
        space
    );
}
