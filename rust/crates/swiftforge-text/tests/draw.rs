//! The frame a harness judges carries the glyphs it draws, not only its boxes.
//!
//! `draw_runs` is a macOS text-system call into a caller's RGBA frame: the same
//! font layout measured, drawn where the run says. These tests drive it with a
//! real font and read the pixels back.

#![cfg(target_os = "macos")]

use swiftforge_text::{draw_runs, FontSpec, RunToDraw};

const WIDTH: usize = 120;
const HEIGHT: usize = 48;

fn frame() -> Vec<u8> {
    vec![255u8; WIDTH * HEIGHT * 4]
}

fn font() -> FontSpec {
    FontSpec {
        family: "Helvetica".to_string(),
        weight: 400,
        italic: false,
    }
}

#[test]
fn a_run_puts_glyphs_in_the_frame() {
    let mut pixels = frame();
    let face = font();
    let runs = [RunToDraw {
        text: "A",
        font: &face,
        size: 32.0,
        letter_spacing: 0.0,
        color: (0, 0, 0),
        x: 4.0,
        baseline_y: 36.0,
    }];
    assert!(draw_runs(WIDTH, HEIGHT, &mut pixels, &runs), "a macOS frame draws");
    let dark = pixels.chunks(4).filter(|p| p[0] < 128).count();
    assert!(dark > 20, "the glyph covers pixels: {dark} dark pixels");
}

#[test]
fn an_empty_run_list_leaves_the_frame_alone() {
    let mut pixels = frame();
    assert!(draw_runs(WIDTH, HEIGHT, &mut pixels, &[]));
    assert!(
        pixels.iter().step_by(4).all(|&r| r == 255),
        "nothing to draw, nothing painted"
    );
}

#[test]
fn the_run_colour_reaches_the_pixels() {
    let mut pixels = frame();
    let face = font();
    let runs = [RunToDraw {
        text: "A",
        font: &face,
        size: 32.0,
        letter_spacing: 0.0,
        color: (255, 0, 0),
        x: 4.0,
        baseline_y: 36.0,
    }];
    assert!(draw_runs(WIDTH, HEIGHT, &mut pixels, &runs));
    let red = pixels
        .chunks(4)
        .any(|p| p[0] > 200 && p[1] < 80 && p[2] < 80);
    assert!(red, "the run's own colour is the one painted");
}

#[test]
fn a_letter_spaced_run_is_wider_than_a_plain_one() {
    let face = font();
    let mut plain = frame();
    let mut spaced = frame();
    let plain_runs = [RunToDraw {
        text: "IIII",
        font: &face,
        size: 32.0,
        letter_spacing: 0.0,
        color: (0, 0, 0),
        x: 2.0,
        baseline_y: 36.0,
    }];
    let spaced_runs = [RunToDraw {
        letter_spacing: 8.0,
        ..plain_runs[0]
    }];
    assert!(draw_runs(WIDTH, HEIGHT, &mut plain, &plain_runs));
    assert!(draw_runs(WIDTH, HEIGHT, &mut spaced, &spaced_runs));
    let right_edge = |pixels: &[u8]| {
        (0..WIDTH)
            .rev()
            .find(|&x| (0..HEIGHT).any(|y| pixels[(y * WIDTH + x) * 4] < 128))
            .unwrap_or(0)
    };
    assert!(
        right_edge(&spaced) > right_edge(&plain),
        "letter-spacing moves the glyphs apart: {} vs {}",
        right_edge(&spaced),
        right_edge(&plain)
    );
}
