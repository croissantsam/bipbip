//! Web fonts: a face loaded from bytes, bound to the CSS family that declares it.
//!
//! `@font-face` gives a family a file. CoreText registers the file under its own
//! PostScript name, not under the author's family, so the mapping lives here:
//! the cascade asks [`has_font_face`] whether a declared family is real, and
//! layout resolves the family to [`registered_face`], the name the shell must
//! draw with. Both answers come from one registry, so the face layout measures
//! and the face the shell draws cannot disagree.
//!
//! Registration is process-wide because CoreText's font manager is. A second
//! page that declares the same family and file reuses the binding.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// CSS family (lowercased) -> PostScript name CoreText registered.
static FACES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn faces() -> &'static Mutex<HashMap<String, String>> {
    FACES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether a family has a face this engine loaded.
pub fn has_font_face(family: &str) -> bool {
    let family = family.trim().to_ascii_lowercase();
    faces().lock().map(|f| f.contains_key(&family)).unwrap_or(false)
}

/// The PostScript name of the face bound to `family`, when one is bound.
pub fn registered_face(family: &str) -> Option<String> {
    let family = family.trim().to_ascii_lowercase();
    faces().lock().ok()?.get(&family).cloned()
}

/// Whether `name` is the PostScript name of a face this engine loaded.
///
/// Layout carries that name in a run, so the shaper meets it as a family; the
/// registry tells the two apart from a namesake the platform might resolve on
/// its own.
pub fn is_registered_postscript(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    faces()
        .lock()
        .map(|f| f.values().any(|v| v.eq_ignore_ascii_case(&name)))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::ptr;

    use super::faces;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDataRef = *const c_void;
    type CGDataProviderRef = *const c_void;
    type CGFontRef = *const c_void;
    type CFIndex = isize;
    /// `kCFStringEncodingUTF8`.
    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    #[link(name = "CoreGraphics", kind = "framework")]
    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        fn CFDataCreate(
            allocator: CFTypeRef,
            bytes: *const u8,
            length: CFIndex,
        ) -> CFDataRef;
        fn CFRelease(cf: CFTypeRef);
        fn CFStringGetCString(
            string: CFStringRef,
            buffer: *mut u8,
            buffer_size: CFIndex,
            encoding: u32,
        ) -> u8;
        fn CGDataProviderCreateWithCFData(data: CFDataRef) -> CGDataProviderRef;
        fn CGDataProviderRelease(provider: CGDataProviderRef);
        fn CGFontCreateWithDataProvider(provider: CGDataProviderRef) -> CGFontRef;
        fn CGFontCopyPostScriptName(font: CGFontRef) -> CFStringRef;
        fn CTFontManagerRegisterGraphicsFont(
            font: CGFontRef,
            error: *mut CFTypeRef,
        ) -> bool;
    }

    /// Register `bytes` as a face and bind it to `family`.
    ///
    /// Answers `false` when the file is not a font CoreText can register; the
    /// declared family then stays unloaded and the cascade drops it, as before.
    pub fn bind_face(family: &str, bytes: &[u8]) -> bool {
        if family.trim().is_empty() || bytes.is_empty() {
            return false;
        }
        unsafe {
            let data = CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as CFIndex);
            if data.is_null() {
                return false;
            }
            let provider = CGDataProviderCreateWithCFData(data);
            CFRelease(data);
            if provider.is_null() {
                return false;
            }
            let font = CGFontCreateWithDataProvider(provider);
            CGDataProviderRelease(provider);
            if font.is_null() {
                return false;
            }
            let name = CGFontCopyPostScriptName(font);
            if name.is_null() {
                CFRelease(font);
                return false;
            }
            let ok = CTFontManagerRegisterGraphicsFont(font, ptr::null_mut());
            let mut buffer = [0u8; 256];
            let read = CFStringGetCString(
                name,
                buffer.as_mut_ptr(),
                buffer.len() as CFIndex,
                CF_STRING_ENCODING_UTF8,
            );
            CFRelease(name);
            CFRelease(font);
            if !ok || read == 0 {
                return false;
            }
            let len = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
            let postscript = String::from_utf8_lossy(&buffer[..len]).into_owned();
            if postscript.is_empty() {
                return false;
            }
            if let Ok(mut faces) = faces().lock() {
                faces.insert(family.trim().to_ascii_lowercase(), postscript);
                return true;
            }
            false
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::bind_face;

/// No platform font manager, so no face can be loaded: the declared family is
/// never real and the cascade drops it (the deterministic shaper has one face).
#[cfg(not(target_os = "macos"))]
pub fn bind_face(_family: &str, _bytes: &[u8]) -> bool {
    false
}
