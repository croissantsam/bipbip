//! What the last frame changed, and a copy of one region of it (ADR 0055 D3).
//!
//! A host that shows a frame needs two answers: which part of the surface the
//! render moved, and the pixels of that part. Without them a shell copies the
//! whole surface on every keystroke — 16.4 MB at 2× for a 1280×800 viewport.
//!
//! The damage describes the **last rendered** frame. A caller must read it in
//! the same engine job as the render that produced it: another call on the same
//! page replaces it, and the rects then belong to a frame the caller never saw.
//!
//! A rect list is the policy the renderer already computes
//! (`swiftforge-renderer/src/damage.rs`); the local engine answers at most one
//! rect, because its own diff narrows a mutation to one region. Zero rects mean
//! the pixels did not move; a full-surface rect means the frame repainted
//! everything.

use std::ptr;

use crate::{
    err, ok, on_owner_thread, wrong_thread, SFPage, SFStatus, SF_ERR_INVALID_ARG,
    SF_ERR_INVALID_HANDLE,
};

/// A damaged rectangle, in device pixels.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SFRect {
    /// Left edge, in device pixels from the surface's left edge.
    pub x: i32,
    /// Top edge, in device pixels from the surface's top edge.
    pub y: i32,
    /// Width in device pixels; never zero for a rect the engine reports.
    pub width: u32,
    /// Height in device pixels; never zero for a rect the engine reports.
    pub height: u32,
}

impl SFRect {
    /// A rect already in device pixels, as the renderer reports it.
    pub(crate) fn from_ipc(rect: &swiftforge_ipc::Rect) -> Self {
        SFRect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }

    /// The whole surface: what a frame that repainted everything reports.
    pub(crate) fn surface(width: u32, height: u32) -> Self {
        SFRect {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// Clip the local engine's float rect to the surface, in device pixels.
    ///
    /// The page's damage is a float rect in device pixels; it can round a
    /// fraction outside the canvas, and a caller must never be handed a rect
    /// that reads past the buffer. A rect that clips to nothing answers `None`,
    /// which is the same as "nothing changed".
    pub(crate) fn clip(x: f32, y: f32, width: f32, height: f32, sw: usize, sh: usize) -> Option<Self> {
        if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
            return None;
        }
        let left = x.floor().max(0.0);
        let top = y.floor().max(0.0);
        let right = (x + width).ceil().min(sw as f32);
        let bottom = (y + height).ceil().min(sh as f32);
        if right <= left || bottom <= top {
            return None;
        }
        Some(SFRect {
            x: left as i32,
            y: top as i32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        })
    }
}

/// How many rectangles the last frame reported as changed. Zero means the
/// pixels were identical to the previous frame, so a host that already shows
/// that frame has nothing to do.
#[no_mangle]
pub extern "C" fn sf_page_damage_count(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_damage_count");
        return 0;
    }
    let page = unsafe { &*page };
    page.backend
        .as_ref()
        .map_or(0, |backend| backend.damage_rects().len())
}

/// Write rectangle `index` of the last frame's damage to `out`.
///
/// Index is bounded by [`sf_page_damage_count`]; an index past the end is
/// refused with `SF_ERR_INVALID_ARG` rather than answering an empty rect,
/// because a host that patches the wrong thing shows stale pixels.
#[no_mangle]
pub extern "C" fn sf_page_damage_rect(page: *mut SFPage, index: usize, out: *mut SFRect) -> SFStatus {
    if page.is_null() || out.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or rect");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_damage_rect");
    }
    let page = unsafe { &*page };
    let rects = page
        .backend
        .as_ref()
        .map(|backend| backend.damage_rects())
        .unwrap_or_default();
    let Some(rect) = rects.get(index).copied() else {
        return err(
            SF_ERR_INVALID_ARG,
            &format!("damage rect {index} of {}", rects.len()),
        );
    };
    unsafe { *out = rect };
    ok()
}

/// How far the last frame scrolled, in device pixels. A negative value moved
/// the content up (the page scrolled down).
///
/// A host that patches must move the pixels it already shows by this much
/// first: the damaged band is painted over the *scrolled* image, so patching it
/// in place leaves the rest of the frame at the old offset.
#[no_mangle]
pub extern "C" fn sf_page_damage_shift(page: *mut SFPage) -> i32 {
    if page.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_damage_shift");
        return 0;
    }
    let page = unsafe { &*page };
    page.backend
        .as_ref()
        .map_or(0, |backend| backend.damage_shift())
}

/// Whether the host should draw this page at `now_ms` (ADR 0055 D1).
///
/// `now_ms` is the host's monotonic clock in milliseconds (`CACurrentMediaTime`
/// × 1000), the same clock on every call. The page measures the gap between two
/// ticks, so a timer due in 50 ms fires about 50 ms later whatever the display's
/// period is. `true` means a frame is worth its tens of milliseconds; `false`
/// means the page has no pending animation, no pending animation frame and no
/// due timer, so the host can drop the tick and ask again at the next one.
///
/// A display link asks this on every refresh: it must cost one call and no
/// style, layout or raster work.
#[no_mangle]
pub extern "C" fn sf_page_frame_due(page: *mut SFPage, now_ms: f64) -> bool {
    if page.is_null() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_frame_due");
        return false;
    }
    let page = unsafe { &mut *page };
    page.backend
        .as_mut()
        .map_or(false, |backend| backend.frame_due(now_ms))
}

/// Tell the page whether its window is on screen (ADR 0055 D1).
///
/// A hidden page is not drawn, but its timers still fire: the display link asks
/// [`sf_page_frame_due`], which answers `true` for a due timer even when hidden.
/// The host sends `false` for a covered window, a minimised one and a background
/// tab, and `true` when the page is visible again.
#[no_mangle]
pub extern "C" fn sf_page_set_visible(page: *mut SFPage, visible: bool) {
    if page.is_null() {
        return;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_set_visible");
        return;
    }
    let page = unsafe { &mut *page };
    if let Some(backend) = page.backend.as_mut() {
        backend.set_visible(visible);
    }
}

/// Copy the pixels of one rectangle of the last frame into `out`, one row of
/// `width * 4` bytes at a time, at `stride` bytes per row.
///
/// **`out` is the first row of the rect, not the frame.** The rect's own
/// position is not applied here: to patch a frame in place, the caller passes
/// `frame + y * stride + x * 4`. Passing the frame's base pointer writes the
/// rect at the top-left corner, which is a stale frame nobody can see.
///
/// This is [`crate::sf_page_copy_pixels`] narrowed to a region, so a host keeps
/// the buffer it already shows and patches only what changed. `out_len` must
/// cover the last row: `(h - 1) * stride + w * 4`. Returns the bytes copied
/// (`w * 4 * h`), or 0 on error — a rect outside the surface, a short buffer, or
/// a stride narrower than one row is refused, never clipped, so a bad rect
/// cannot silently show the wrong pixels.
#[no_mangle]
pub extern "C" fn sf_page_copy_pixels_rect(
    page: *mut SFPage,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    stride: usize,
    out: *mut u8,
    out_len: usize,
) -> usize {
    if page.is_null() || out.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_copy_pixels_rect");
        return 0;
    }
    if x < 0 || y < 0 || width == 0 || height == 0 {
        err(SF_ERR_INVALID_ARG, "empty or negative pixel rect");
        return 0;
    }
    let page = unsafe { &*page };
    let Some((pixels, sw, sh)) = page.backend.as_ref().and_then(|backend| backend.pixels()) else {
        return 0;
    };
    let (sw, sh) = (sw as usize, sh as usize);
    let (x, y) = (x as usize, y as usize);
    let (w, h) = (width as usize, height as usize);
    if x + w > sw || y + h > sh {
        err(
            SF_ERR_INVALID_ARG,
            &format!("rect {x},{y} {w}x{h} outside the {sw}x{sh} surface"),
        );
        return 0;
    }
    let row_bytes = w * 4;
    if stride < row_bytes {
        err(
            SF_ERR_INVALID_ARG,
            &format!("stride {stride} narrower than a {row_bytes}-byte row"),
        );
        return 0;
    }
    let needed = (h - 1) * stride + row_bytes;
    if out_len < needed {
        err(
            SF_ERR_INVALID_ARG,
            &format!("buffer of {out_len} bytes, {needed} needed"),
        );
        return 0;
    }
    let surface_row = sw * 4;
    for row in 0..h {
        let src = (y + row) * surface_row + x * 4;
        let dst = row * stride;
        // Both sides were checked above, so this stays inside each buffer.
        unsafe {
            ptr::copy_nonoverlapping(pixels.as_ptr().add(src), out.add(dst), row_bytes);
        }
    }
    row_bytes * h
}
