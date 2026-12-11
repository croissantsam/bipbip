//! The damage ABI (ADR 0055, D3): what the last frame changed, and how to copy
//! one region of it.
//!
//! These tests drive the in-process engine, so the local backend answers them:
//! its diff narrows a mutation to one rect, and a full frame or a scroll is the
//! whole surface. The renderer's own list is pinned in
//! `swiftforge-renderer/tests/process.rs`, where a real process is spawned.

use std::ffi::{CStr, CString};

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make_engine() -> *mut SFEngine {
    in_process();
    let ua = cstr("test");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(engine, true);
    assert!(!engine.is_null());
    engine
}

fn last_err() -> String {
    let p = sf_engine_last_error();
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// The two-box fixture the rectangles are checked against.
fn fixture() -> CString {
    cstr(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/damage.html"
    ))
}

fn rect_of(page: *mut SFPage, index: usize) -> SFRect {
    let mut rect = SFRect::default();
    let st = sf_page_damage_rect(page, index, &mut rect);
    assert_eq!(st.code, 0, "damage rect {index}: {}", last_err());
    rect
}

/// A frame reports device pixels, not CSS ones, and a mutation reports the
/// region it touched instead of the whole surface.
#[test]
fn a_damage_rect_crosses_the_abi_in_device_pixels() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let path = fixture();
    assert_eq!(
        sf_page_load_file(engine, page, path.as_ptr()).code,
        0,
        "load: {}",
        last_err()
    );
    let (w, h) = (sf_page_width(page), sf_page_height(page));
    assert!(w > 0 && h > 0, "the page rendered a surface");

    // The first frame repainted everything, and says so in pixels.
    assert_eq!(sf_page_damage_count(page), 1, "a first frame is one rect");
    let first = rect_of(page, 0);
    assert_eq!(
        first,
        SFRect {
            x: 0,
            y: 0,
            width: w,
            height: h
        },
        "a first frame damages the whole surface in device pixels"
    );

    // One 40x40 box turns blue: the damage is that box, not the viewport.
    let script = cstr("document.getElementById('a').style.background = '#0000ff'");
    assert_eq!(sf_page_eval(page, script.as_ptr()).code, 0, "{}", last_err());
    assert_eq!(sf_page_damage_count(page), 1, "one box changed");
    let damaged = rect_of(page, 0);
    assert!(
        damaged.width < w && damaged.height < h,
        "the damage must be the box, not the surface: {damaged:?} against {w}x{h}"
    );
    assert!(
        damaged.x as u32 + damaged.width <= w && damaged.y as u32 + damaged.height <= h,
        "the damage stays inside the surface: {damaged:?}"
    );
    assert!(
        damaged.x <= 20 && damaged.x + damaged.width as i32 >= 60,
        "the box at x=20..60 is covered: {damaged:?}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A render that changes nothing reports no damage: a host that already shows
/// the frame has no work, and no stale patch is applied.
#[test]
fn an_unchanged_frame_reports_zero_rects() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let path = fixture();
    assert_eq!(sf_page_load_file(engine, page, path.as_ptr()).code, 0);

    sf_page_render(page);
    assert_eq!(
        sf_page_damage_count(page),
        0,
        "the same document repainted nothing"
    );
    sf_page_render(page);
    assert_eq!(sf_page_damage_count(page), 0, "and still nothing");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A rect copy fills the caller's rows at the caller's stride, leaves the
/// padding alone, and matches the same pixels in the full frame.
#[test]
fn a_rect_copy_lands_on_the_stride_the_caller_asked_for() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let path = fixture();
    assert_eq!(sf_page_load_file(engine, page, path.as_ptr()).code, 0);
    let (w, h) = (sf_page_width(page), sf_page_height(page));

    let mut whole = vec![0u8; (w * h * 4) as usize];
    let n = sf_page_copy_pixels(page, whole.as_mut_ptr(), whole.len());
    assert_eq!(n as u32, w * h * 4);

    // A rect inside the first box, on a row that carries padding.
    let (x, y, rw, rh) = (24i32, 28i32, 16u32, 8u32);
    let stride = rw as usize * 4 + 12;
    // One full stride per row, so the check can read the padding of the last
    // row too. The engine needs `(h - 1) * stride + row`, so a longer buffer is
    // accepted on purpose.
    let mut patched = vec![0xAAu8; rh as usize * stride];
    let copied = sf_page_copy_pixels_rect(
        page,
        x,
        y,
        rw,
        rh,
        stride,
        patched.as_mut_ptr(),
        patched.len(),
    );
    assert_eq!(
        copied,
        rw as usize * 4 * rh as usize,
        "every byte of the rect was copied: {}",
        last_err()
    );

    for row in 0..rh as usize {
        let src = ((y as usize + row) * w as usize + x as usize) * 4;
        let dst = row * stride;
        assert_eq!(
            &patched[dst..dst + rw as usize * 4],
            &whole[src..src + rw as usize * 4],
            "row {row} of the rect matches the full frame"
        );
        assert!(
            patched[dst + rw as usize * 4..dst + stride]
                .iter()
                .all(|b| *b == 0xAA),
            "row {row}: the padding past the row is untouched"
        );
    }

    // A rect that runs off the surface is refused, not clipped: a short copy
    // would show the wrong pixels silently.
    let mut buf = vec![0u8; 64 * 64 * 4];
    assert_eq!(
        sf_page_copy_pixels_rect(page, w as i32 - 1, 0, 8, 8, 32, buf.as_mut_ptr(), buf.len()),
        0,
        "a rect past the right edge is refused"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
