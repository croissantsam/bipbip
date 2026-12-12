//! CoreText shaping: the engine measures text with the same text system the
//! shell draws it with, so a line's computed width is the width on screen.
//!
//! The shell draws each run as a `CTLine` built from the font the cascade
//! resolved (family, weight, slope), see `TextRunAttrs.make` in
//! `PageSurfaceView.swift`. This module builds the same font through the same
//! CoreText calls and reads the same numbers: `CTLineGetTypographicBounds` for the
//! width and ascent/descent, and `CTLineGetOffsetForStringIndex` for per-character
//! advances. Because the line is a CoreText line, missing glyphs cascade to
//! fallback fonts exactly as they do when drawing — the advance of an emoji is the
//! emoji's advance, not an estimate.

use std::ffi::c_void;
use std::ptr;

use crate::draw::RunToDraw;
use crate::shaper::{BuiltInShaper, FontSpec, ShapedText, Shaper};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAttributedStringRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CTFontRef = *const c_void;
type CTFontDescriptorRef = *const c_void;
type CTLineRef = *const c_void;
type CFIndex = isize;
type CGFloat = f64;

/// `kCTFontUIFontSystem`: the font the shell asks for when it draws.
const UI_FONT_SYSTEM: u32 = 2;
/// `kCGImageAlphaPremultipliedLast`: RGBA bytes, first row first.
const CG_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
/// `kCTFontBoldTrait` / `kCTFontItalicTrait` (`CTFontSymbolicTraits`).
const SYMBOLIC_BOLD: u32 = 1 << 1;
const SYMBOLIC_ITALIC: u32 = 1 << 0;
/// `CFNumberType`: `kCFNumberSInt32Type`, `kCFNumberFloat32Type`.
const CF_NUMBER_SINT32: isize = 3;
const CF_NUMBER_FLOAT32: isize = 5;
/// `kCFStringEncodingUTF8`.
const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "CoreText", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCharacters(
        alloc: CFAllocatorRef,
        chars: *const u16,
        num_chars: CFIndex,
    ) -> CFStringRef;
    fn CFAttributedStringCreate(
        alloc: CFAllocatorRef,
        string: CFStringRef,
        attributes: CFDictionaryRef,
    ) -> CFAttributedStringRef;
    fn CFDictionaryCreate(
        alloc: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFNumberCreate(alloc: CFAllocatorRef, the_type: isize, value: *const c_void) -> CFTypeRef;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut u8,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> u8;

    static kCTFontAttributeName: CFStringRef;
    static kCTFontFamilyNameAttribute: CFStringRef;
    static kCTFontTraitsAttribute: CFStringRef;
    static kCTFontSymbolicTrait: CFStringRef;
    static kCTFontWeightTrait: CFStringRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;

    fn CTFontCreateUIFontForLanguage(
        ui_type: u32,
        size: CGFloat,
        language: CFStringRef,
    ) -> CTFontRef;
    fn CTFontCreateWithName(name: CFStringRef, size: CGFloat, matrix: *const c_void) -> CTFontRef;
    fn CTFontCreateWithFontDescriptor(
        descriptor: CTFontDescriptorRef,
        size: CGFloat,
        matrix: *const c_void,
    ) -> CTFontRef;
    fn CTFontCreateCopyWithSymbolicTraits(
        font: CTFontRef,
        size: CGFloat,
        matrix: *const c_void,
        sym_trait_value: u32,
        sym_trait_mask: u32,
    ) -> CTFontRef;
    fn CTFontDescriptorCreateWithAttributes(attributes: CFDictionaryRef) -> CTFontDescriptorRef;
    fn CTFontCopyPostScriptName(font: CTFontRef) -> CFStringRef;
    fn CTLineCreateWithAttributedString(string: CFAttributedStringRef) -> CTLineRef;
    fn CTLineGetTypographicBounds(
        line: CTLineRef,
        ascent: *mut CGFloat,
        descent: *mut CGFloat,
        leading: *mut CGFloat,
    ) -> CGFloat;
    fn CTLineGetOffsetForStringIndex(
        line: CTLineRef,
        index: CFIndex,
        secondary: *mut CGFloat,
    ) -> CGFloat;

    static kCTKernAttributeName: CFStringRef;
    static kCTForegroundColorAttributeName: CFStringRef;
    fn CTLineDraw(line: CTLineRef, ctx: *mut c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *const c_void;
    fn CGColorSpaceRelease(space: *const c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextRelease(ctx: *mut c_void);
    fn CGContextTranslateCTM(ctx: *mut c_void, x: CGFloat, y: CGFloat);
    fn CGContextScaleCTM(ctx: *mut c_void, x: CGFloat, y: CGFloat);
    fn CGContextSetRGBFillColor(ctx: *mut c_void, r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat);
    fn CGContextSetTextPosition(ctx: *mut c_void, x: CGFloat, y: CGFloat);
    fn CGColorCreate(space: *const c_void, components: *const CGFloat) -> *const c_void;
}

/// The system UI font at `size`, or Helvetica if the system font cannot be had
/// (the same fallback the shell uses, so the two cannot disagree).
fn system_font(size: f32) -> CTFontRef {
    unsafe {
        let font = CTFontCreateUIFontForLanguage(UI_FONT_SYSTEM, size as CGFloat, ptr::null());
        if !font.is_null() {
            return font;
        }
        let name: Vec<u16> = "Helvetica".encode_utf16().collect();
        let string =
            CFStringCreateWithCharacters(ptr::null(), name.as_ptr(), name.len() as CFIndex);
        if string.is_null() {
            return ptr::null();
        }
        let font = CTFontCreateWithName(string, size as CGFloat, ptr::null());
        CFRelease(string);
        font
    }
}

/// A `CFString` from a Rust string, or null.
fn cf_string(text: &str) -> CFStringRef {
    let units: Vec<u16> = text.encode_utf16().collect();
    unsafe { CFStringCreateWithCharacters(ptr::null(), units.as_ptr(), units.len() as CFIndex) }
}

/// The font a run is drawn with: the family and traits the cascade resolved.
///
/// `PageSurfaceView.swift` builds the same font with the same calls, so the font
/// layout measures is the font the shell draws. A named family asks CoreText for
/// the face matching the requested weight and slope; the system family (empty
/// name) starts from the system UI font and asks for its bold/italic faces.
fn font_for(spec: &FontSpec, size: f32) -> CTFontRef {
    unsafe {
        // A family a `@font-face` loaded: CoreText registered the file under its
        // PostScript name, and that name is what layout resolved. Asking for the
        // PostScript name is what makes the shell draw the same face.
        let loaded = crate::webfonts::registered_face(&spec.family).or_else(|| {
            crate::webfonts::is_registered_postscript(&spec.family).then(|| spec.family.clone())
        });
        if let Some(face) = loaded {
            let name = cf_string(&face);
            if !name.is_null() {
                let base = CTFontCreateWithName(name, size as CGFloat, ptr::null());
                CFRelease(name);
                if !base.is_null() {
                    return with_traits(base, spec, size);
                }
            }
        }
        if spec.family.is_empty() {
            return with_traits(system_font(size), spec, size);
        }

        let family = cf_string(&spec.family);
        if family.is_null() {
            return system_font(size);
        }
        // `kCTFontTraitsAttribute` carries the weight (a float in -1..1) and the
        // symbolic bits, which together pick the family's nearest face.
        let weight = spec.weight_trait();
        let weight_number = CFNumberCreate(
            ptr::null(),
            CF_NUMBER_FLOAT32,
            &weight as *const f32 as *const c_void,
        );
        let symbolic = (if spec.is_bold() { SYMBOLIC_BOLD } else { 0 })
            | (if spec.italic { SYMBOLIC_ITALIC } else { 0 });
        let symbolic_number = CFNumberCreate(
            ptr::null(),
            CF_NUMBER_SINT32,
            &symbolic as *const u32 as *const c_void,
        );
        if weight_number.is_null() || symbolic_number.is_null() {
            CFRelease(family);
            return system_font(size);
        }
        let trait_keys = [kCTFontWeightTrait, kCTFontSymbolicTrait];
        let trait_values = [weight_number, symbolic_number];
        let traits = CFDictionaryCreate(
            ptr::null(),
            trait_keys.as_ptr() as *const *const c_void,
            trait_values.as_ptr() as *const *const c_void,
            2,
            &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
        );
        CFRelease(weight_number);
        CFRelease(symbolic_number);
        if traits.is_null() {
            CFRelease(family);
            return system_font(size);
        }
        let keys = [kCTFontFamilyNameAttribute, kCTFontTraitsAttribute];
        let values = [family, traits];
        let attributes = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr() as *const *const c_void,
            values.as_ptr() as *const *const c_void,
            2,
            &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
        );
        CFRelease(family);
        CFRelease(traits);
        if attributes.is_null() {
            return system_font(size);
        }
        let descriptor = CTFontDescriptorCreateWithAttributes(attributes);
        CFRelease(attributes);
        if descriptor.is_null() {
            return system_font(size);
        }
        let font = CTFontCreateWithFontDescriptor(descriptor, size as CGFloat, ptr::null());
        CFRelease(descriptor);
        if font.is_null() {
            return system_font(size);
        }
        font
    }
}

/// The bold/italic face of `base`, or `base` itself when the request needs no
/// traits or the family has none. The caller's reference is consumed: a styled
/// face replaces it.
fn with_traits(base: CTFontRef, spec: &FontSpec, size: f32) -> CTFontRef {
    unsafe {
        if base.is_null() || (!spec.is_bold() && !spec.italic) {
            return base;
        }
        let traits = (if spec.is_bold() { SYMBOLIC_BOLD } else { 0 })
            | (if spec.italic { SYMBOLIC_ITALIC } else { 0 });
        let styled = CTFontCreateCopyWithSymbolicTraits(
            base,
            size as CGFloat,
            ptr::null(),
            traits,
            traits,
        );
        if styled.is_null() {
            return base;
        }
        CFRelease(base);
        styled
    }
}

/// Shapes text with CoreText using the shell's system UI font.
///
/// Shaping a line is a text-system call, so repeated words — and every word of
/// a re-laid-out box — would pay for it again; a bounded cache keyed by text,
/// size and font keeps layout cost proportional to the distinct text on the page.
#[derive(Debug, Default)]
pub struct CoreTextShaper {
    cache: std::cell::RefCell<std::collections::HashMap<(String, u32, FontSpec), ShapedText>>,
}

impl CoreTextShaper {
    /// The largest number of shaped strings kept before the cache is dropped.
    const CACHE_LIMIT: usize = 4096;
    /// A string longer than this is measured but not cached: a page's enormous
    /// unbreakable run must not pin megabytes of text in a lookup table.
    const CACHE_TEXT_LIMIT: usize = 64 * 1024;
    /// Up to this many characters, every character's advance is reported. Above
    /// it the line's width is still exact, but the per-character detail — which
    /// only glyph-level rendering would read — is skipped: asking CoreText for
    /// five million offsets costs minutes and buys nothing.
    const ADVANCES_LIMIT: usize = 8192;
}

impl Shaper for CoreTextShaper {
    fn shape(&self, text: &str, font_size: f32, font: &FontSpec) -> ShapedText {
        let key = (text.to_string(), font_size.to_bits(), font.clone());
        if let Some(hit) = self.cache.borrow().get(&key) {
            return hit.clone();
        }
        let shaped = self.shape_uncached(text, font_size, font);
        if text.len() <= Self::CACHE_TEXT_LIMIT {
            let mut cache = self.cache.borrow_mut();
            if cache.len() >= Self::CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(key, shaped.clone());
        }
        shaped
    }
}

impl CoreTextShaper {
    /// The PostScript name CoreText resolves for a spec at a size — the face the
    /// shell will draw with. Diagnostics and tests only: the engine itself never
    /// branches on a font name.
    pub fn resolved_face(&self, font: &FontSpec, size: f32) -> Option<String> {
        unsafe {
            let face = font_for(font, size);
            if face.is_null() {
                return None;
            }
            let name = CTFontCopyPostScriptName(face);
            CFRelease(face);
            if name.is_null() {
                return None;
            }
            let mut buffer = [0u8; 256];
            let ok = CFStringGetCString(
                name,
                buffer.as_mut_ptr(),
                buffer.len() as CFIndex,
                CF_STRING_ENCODING_UTF8,
            );
            CFRelease(name);
            if ok == 0 {
                return None;
            }
            let len = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
            Some(String::from_utf8_lossy(&buffer[..len]).into_owned())
        }
    }

    fn shape_uncached(&self, text: &str, font_size: f32, spec: &FontSpec) -> ShapedText {
        // A size of zero or below has no glyphs to measure; the built-in shaper
        // is the honest answer there (and keeps degenerate cases finite).
        if text.is_empty() || !(font_size > 0.0) {
            return BuiltInShaper::default().shape(text, font_size.max(0.0), spec);
        }
        unsafe {
            let fallback = || BuiltInShaper::default().shape(text, font_size, spec);
            let font = font_for(spec, font_size);
            let units: Vec<u16> = text.encode_utf16().collect();
            let cf_text =
                CFStringCreateWithCharacters(ptr::null(), units.as_ptr(), units.len() as CFIndex);
            if font.is_null() || cf_text.is_null() {
                return fallback();
            }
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
            if attributes.is_null() {
                CFRelease(cf_text);
                CFRelease(font);
                return fallback();
            }
            let attributed = CFAttributedStringCreate(ptr::null(), cf_text, attributes);
            CFRelease(attributes);
            CFRelease(cf_text);
            if attributed.is_null() {
                CFRelease(font);
                return fallback();
            }
            let line = CTLineCreateWithAttributedString(attributed);
            CFRelease(attributed);
            CFRelease(font);
            if line.is_null() {
                return fallback();
            }

            let (mut ascent, mut descent, mut leading) = (0.0 as CGFloat, 0.0, 0.0);
            let width = CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading);

            // Advances in UTF-16 index space, one entry per `char`: CoreText
            // places every glyph of the line (including fallback glyphs and
            // combining marks) and its offsets are the positions drawn.
            let chars = text.chars().count();
            let mut advances = Vec::new();
            if chars <= Self::ADVANCES_LIMIT {
                advances.reserve(chars);
                let mut index: CFIndex = 0;
                for ch in text.chars() {
                    let before = CTLineGetOffsetForStringIndex(line, index, ptr::null_mut());
                    index += ch.len_utf16() as CFIndex;
                    let after = CTLineGetOffsetForStringIndex(line, index, ptr::null_mut());
                    advances.push((after - before) as f32);
                }
            }
            CFRelease(line);

            ShapedText {
                text: text.to_string(),
                width: width as f32,
                ascent: ascent as f32,
                descent: descent as f32,
                advances,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Drawing the runs a frame reports
// ---------------------------------------------------------------------------

/// A `CFNumber` holding a float, or null.
fn cf_number(value: f32) -> CFTypeRef {
    unsafe {
        CFNumberCreate(
            ptr::null(),
            CF_NUMBER_FLOAT32,
            &value as *const f32 as *const c_void,
        )
    }
}

/// Draw every run into an RGBA frame, first row first, in frame coordinates.
///
/// The frame is the one the engine's own rasterizer produced: boxes, gradients
/// and images are already there, and this adds the glyphs the shell would draw.
/// `letter-spacing` is a CoreText `kern`; a clip and a rotation on a run are not
/// applied, and `word-spacing` is not, so the caller must not judge those.
pub fn draw_runs(width: usize, height: usize, pixels: &mut [u8], runs: &[RunToDraw<'_>]) -> bool {
    if width == 0 || height == 0 || pixels.len() < width * height * 4 {
        return false;
    }
    if runs.is_empty() {
        return true;
    }
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            return false;
        }
        let ctx = CGBitmapContextCreate(
            pixels.as_mut_ptr() as *mut c_void,
            width,
            height,
            8,
            width * 4,
            space,
            CG_ALPHA_PREMULTIPLIED_LAST,
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            return false;
        }
        // Draw in the frame's own coordinates: the top row is y = 0, so a
        // baseline is measured down from the top edge, as CSS measures it.
        CGContextTranslateCTM(ctx, 0.0, height as CGFloat);
        CGContextScaleCTM(ctx, 1.0, -1.0);
        for run in runs {
            draw_one(ctx, run);
        }
        CGContextRelease(ctx);
    }
    true
}

/// Draw one run. Every Core Foundation object this makes is released here.
fn draw_one(ctx: *mut c_void, run: &RunToDraw<'_>) {
    unsafe {
    if run.text.is_empty() || !(run.size > 0.0) {
        return;
    }
    let font = font_for(run.font, run.size);
    let text = cf_string(run.text);
    if font.is_null() || text.is_null() {
        if !font.is_null() {
            CFRelease(font);
        }
        if !text.is_null() {
            CFRelease(text);
        }
        return;
    }
    let kern = cf_number(run.letter_spacing);
    // `CTLineDraw` paints an attributed string; the run's colour must be part
    // of that string, or the line comes out in the context's default black.
    let space = CGColorSpaceCreateDeviceRGB();
    let components = [
        run.color.0 as CGFloat / 255.0,
        run.color.1 as CGFloat / 255.0,
        run.color.2 as CGFloat / 255.0,
        1.0 as CGFloat,
    ];
    let colour = if space.is_null() {
        ptr::null()
    } else {
        CGColorCreate(space, components.as_ptr())
    };
    if !space.is_null() {
        CGColorSpaceRelease(space);
    }
    let mut keys: Vec<CFTypeRef> = vec![kCTFontAttributeName];
    let mut values: Vec<CFTypeRef> = vec![font];
    if !colour.is_null() {
        keys.push(kCTForegroundColorAttributeName);
        values.push(colour);
    }
    if !kern.is_null() {
        keys.push(kCTKernAttributeName);
        values.push(kern);
    }
    let attributes = CFDictionaryCreate(
        ptr::null(),
        keys.as_ptr(),
        values.as_ptr(),
        keys.len() as CFIndex,
        &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
        &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
    );
    if !kern.is_null() {
        CFRelease(kern);
    }
    if !colour.is_null() {
        CFRelease(colour);
    }
    if attributes.is_null() {
        CFRelease(text);
        CFRelease(font);
        return;
    }
    let attributed = CFAttributedStringCreate(ptr::null(), text, attributes);
    CFRelease(attributes);
    CFRelease(text);
    if attributed.is_null() {
        CFRelease(font);
        return;
    }
    let line = CTLineCreateWithAttributedString(attributed);
    CFRelease(attributed);
    if line.is_null() {
        CFRelease(font);
        return;
    }
    CGContextSetRGBFillColor(
        ctx,
        run.color.0 as CGFloat / 255.0,
        run.color.1 as CGFloat / 255.0,
        run.color.2 as CGFloat / 255.0,
        1.0,
    );
    CGContextSetTextPosition(ctx, run.x as CGFloat, run.baseline_y as CGFloat);
    CTLineDraw(line, ctx);
    CFRelease(line);
    CFRelease(font);
    }
}
