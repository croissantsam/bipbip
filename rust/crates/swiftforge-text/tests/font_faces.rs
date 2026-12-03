#![cfg(target_os = "macos")]
//! A page that asks for a family, a weight or an italic gets that face — and the
//! width layout computes is the width of the face that is drawn.
//!
//! The comparison lines here are built through a *different* CoreText entry point
//! than the shaper uses: a PostScript name (`Menlo-Regular`,
//! `TimesNewRomanPS-BoldMT`) instead of a family descriptor. If the shaper's
//! descriptor resolved the wrong face, these widths would disagree.

use std::ffi::c_void;
use std::ptr;

use swiftforge_text::{CoreTextShaper, FontSpec, Shaper};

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

    fn CTFontCreateWithName(name: CFStringRef, size: CGFloat, matrix: *const c_void) -> CTFontRef;
    fn CTLineCreateWithAttributedString(string: CFAttributedStringRef) -> CTLineRef;
    fn CTLineGetTypographicBounds(
        line: CTLineRef,
        ascent: *mut CGFloat,
        descent: *mut CGFloat,
        leading: *mut CGFloat,
    ) -> CGFloat;
}

fn cf_string(text: &str) -> CFStringRef {
    let units: Vec<u16> = text.encode_utf16().collect();
    unsafe { CFStringCreateWithCharacters(ptr::null(), units.as_ptr(), units.len() as CFIndex) }
}

/// The width of `text` set in the face named by its PostScript name.
fn width_of_face(face: &str, text: &str, size: f32) -> f32 {
    unsafe {
        let name = cf_string(face);
        let font = CTFontCreateWithName(name, size as CGFloat, ptr::null());
        CFRelease(name);
        assert!(!font.is_null(), "the face {face} must exist on this machine");
        let string = cf_string(text);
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
        CFRelease(line);
        CFRelease(attributed);
        CFRelease(attributes);
        CFRelease(string);
        CFRelease(font);
        width as f32
    }
}

fn spec(family: &str, weight: u16, italic: bool) -> FontSpec {
    FontSpec {
        family: family.to_string(),
        weight,
        italic,
    }
}

#[test]
fn a_named_family_is_measured_as_that_family() {
    let shaper = CoreTextShaper::default();
    for text in ["Hello, world", "AVATAR", "iiiiWWWW"] {
        let shaped = shaper.shape(text, 16.0, &spec("Menlo", 400, false));
        let drawn = width_of_face("Menlo-Regular", text, 16.0);
        assert!(
            (shaped.width - drawn).abs() < 0.5,
            "{text:?}: layout says {} in Menlo but Menlo-Regular measures {drawn}",
            shaped.width
        );
    }
}

#[test]
fn a_monospace_family_really_is_monospaced() {
    let shaper = CoreTextShaper::default();
    let menlo = |text: &str| shaper.shape(text, 16.0, &spec("Menlo", 400, false)).width;
    let narrow = menlo("iiii");
    let wide = menlo("WWWW");
    assert!(
        (narrow - wide).abs() < 0.01,
        "Menlo is monospaced, so iiii and WWWW must agree: {narrow} vs {wide}"
    );
    // And it is not the system face, which is what the engine drew before.
    let system = shaper.shape("iiii", 16.0, &FontSpec::default()).width;
    assert!(
        (narrow - system).abs() > 1.0,
        "asking for Menlo must change the width, not silently draw the system font"
    );
}

#[test]
fn a_bold_weight_is_the_bolds_metrics() {
    let shaper = CoreTextShaper::default();
    let text = "Hello, world";
    let regular = shaper.shape(text, 16.0, &spec("Times New Roman", 400, false));
    let bold = shaper.shape(text, 16.0, &spec("Times New Roman", 700, false));
    let drawn_bold = width_of_face("TimesNewRomanPS-BoldMT", text, 16.0);
    assert!(
        bold.width > regular.width,
        "bold must be wider than regular: {} vs {}",
        bold.width,
        regular.width
    );
    assert!(
        (bold.width - drawn_bold).abs() < 0.5,
        "the bold run must be measured as the bold face: {} vs {drawn_bold}",
        bold.width
    );
    assert!(
        bold.ascent >= regular.ascent,
        "bold must not lose ascent: {} vs {}",
        bold.ascent,
        regular.ascent
    );
}

#[test]
fn italic_resolves_to_an_italic_face() {
    let shaper = CoreTextShaper::default();
    let italic = spec("Times New Roman", 400, true);
    let face = shaper.resolved_face(&italic, 16.0).expect("an italic face");
    assert!(
        face.contains("Italic"),
        "font-style: italic must resolve to an italic face, got {face}"
    );
    let shaped = shaper.shape("Hello, world", 16.0, &italic);
    let drawn = width_of_face("TimesNewRomanPS-ItalicMT", "Hello, world", 16.0);
    assert!(
        (shaped.width - drawn).abs() < 0.5,
        "the italic run must be measured as the italic face: {} vs {drawn}",
        shaped.width
    );
}

#[test]
fn a_bold_system_font_is_the_system_bold() {
    let shaper = CoreTextShaper::default();
    let regular = shaper.resolved_face(&FontSpec::default(), 16.0).expect("system face");
    let bold_spec = FontSpec { weight: 700, ..Default::default() };
    let bold = shaper.resolved_face(&bold_spec, 16.0).expect("bold system face");
    assert_ne!(
        regular, bold,
        "font-weight: 700 without a family must pick the system bold face, both resolved to {regular}"
    );
    let italic_spec = FontSpec { italic: true, ..Default::default() };
    let italic = shaper.resolved_face(&italic_spec, 16.0).expect("italic system face");
    assert_ne!(regular, italic, "the system italic face must be reachable");
}

#[test]
fn an_unknown_family_still_measures_something() {
    let shaper = CoreTextShaper::default();
    let shaped = shaper.shape("Hello", 16.0, &spec("No Such Family On This Mac", 400, false));
    assert!(shaped.width > 0.0, "a missing family must fall back, not collapse");
    assert!(
        shaper.resolved_face(&spec("No Such Family On This Mac", 400, false), 16.0).is_some(),
        "the fallback face must still be a real font"
    );
}
