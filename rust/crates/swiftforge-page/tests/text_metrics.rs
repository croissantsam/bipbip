#![cfg(target_os = "macos")]
//! A page's text sits where the drawn width puts it: centring uses the shaper's
//! width (not a character count) and the baseline is the font's ascent — the
//! same numbers the shell's CoreText drawing uses.

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_text::{CoreTextShaper, Shaper, FontSpec};

/// A 200px-wide centred div in a body with no margin, so a run starts at
/// `(200 - width) / 2`.
fn run(text: &str) -> (f32, f32, f32) {
    let mut page = InteractivePage::new(
        &format!(
            "<html><body style='margin:0'>\
             <div style='width:200px;text-align:center'>{text}</div></body></html>"
        ),
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://a.example/page.html".to_string());
    page.render();
    let runs = page.text_runs();
    let found = runs
        .iter()
        .find(|run| run.text.contains(text))
        .unwrap_or_else(|| panic!("no run for {text:?}: {runs:?}"));
    (found.x, found.baseline_y, found.font_size)
}

#[test]
fn centring_uses_the_drawn_width() {
    let shaper = CoreTextShaper::default();
    let (x_narrow, _, size) = run("iiiiiiii");
    let (x_wide, _, _) = run("WWWWWWWW");
    let narrow = shaper.shape("iiiiiiii", size, &FontSpec::default()).width;
    let wide = shaper.shape("WWWWWWWW", size, &FontSpec::default()).width;

    assert!(
        narrow < wide,
        "the shaper must see the two words differently: {narrow} vs {wide}"
    );
    assert!(
        (x_narrow - (200.0 - narrow) / 2.0).abs() < 1.0,
        "the narrow word is centred at {x_narrow} but its drawn width is {narrow}"
    );
    assert!(
        (x_wide - (200.0 - wide) / 2.0).abs() < 1.0,
        "the wide word is centred at {x_wide} but its drawn width is {wide}"
    );
    assert!(
        x_wide < x_narrow - 5.0,
        "eight Ws must start further left than eight is: {x_wide} vs {x_narrow}"
    );
}

#[test]
fn the_baseline_is_the_fonts_ascent() {
    let shaper = CoreTextShaper::default();
    let (_, baseline, size) = run("Hello");
    let ascent = shaper.shape("Hello", size, &FontSpec::default()).ascent;
    assert!(
        (baseline - ascent).abs() < 1.0,
        "the baseline is at {baseline} but the font's ascent is {ascent}"
    );
    assert!(
        (baseline - size * 0.8).abs() > 0.5,
        "the baseline must come from the font, not the old 0.8 em guess ({})",
        size * 0.8
    );
}
