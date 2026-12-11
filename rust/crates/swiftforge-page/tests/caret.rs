#![cfg(target_os = "macos")]
//! The caret and the selected range paint where the document says: a click puts
//! the caret between two glyphs, a typed character moves it, and a text
//! control's selection paints a band behind its values.
//!
//! Set in monospace so the expected columns are arithmetic: Menlo at 20 px
//! advances about 12.04 px a glyph.

use swiftforge_page::{InteractivePage, Viewport};

/// The colour the engine paints a caret with (`CARET` in
/// `interactive/editing.rs`).
const CARET: (u8, u8, u8) = (0x0a, 0x5f, 0xd6);
/// The colour it paints a selected range with.
const SELECTION: (u8, u8, u8) = (0xb3, 0xd7, 0xff);

struct Paint {
    width: usize,
    pixels: Vec<u8>,
}

impl Paint {
    fn of(page: &InteractivePage) -> Paint {
        let canvas = page.canvas().expect("canvas");
        Paint {
            width: canvas.width as usize,
            pixels: canvas.pixels.clone(),
        }
    }

    /// The columns that hold `color`.
    fn columns(&self, color: (u8, u8, u8)) -> Vec<usize> {
        let mut out = Vec::new();
        for (index, px) in self.pixels.chunks_exact(4).enumerate() {
            if (px[0], px[1], px[2]) == color {
                out.push(index % self.width);
            }
        }
        out
    }

    fn count(&self, color: (u8, u8, u8)) -> usize {
        self.pixels
            .chunks_exact(4)
            .filter(|px| (px[0], px[1], px[2]) == color)
            .count()
    }
}

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 200.0,
        },
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    page
}

#[test]
fn the_caret_is_painted_where_the_document_says() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <div id='e' contenteditable style='font-family:monospace;font-size:20px;line-height:24px'>abcdef</div>\
         </body></html>",
    );
    // A click two glyphs in (Menlo at 20 px is 12.04 px a glyph) puts the caret
    // between `b` and `c`, not at the end.
    page.click_at(27.0, 8.0);
    page.render();
    let paint = Paint::of(&page);
    let columns = paint.columns(CARET);
    assert!(
        paint.count(CARET) >= 20,
        "a caret must paint a visible bar: {} pixel(s)",
        paint.count(CARET)
    );
    assert!(
        columns.iter().all(|&x| (23..=26).contains(&x)),
        "the caret sits after two 12 px glyphs: {columns:?}"
    );

    // A typed character goes in there, and the caret moves past it.
    assert!(page.key("X"), "the editable host must take the key");
    page.render();
    let text = page
        .run_script("document.getElementById('e').textContent")
        .expect("text")
        .to_string();
    assert_eq!(text, "abXcdef", "the character lands at the caret");
    let paint = Paint::of(&page);
    let columns = paint.columns(CARET);
    assert!(
        columns.iter().all(|&x| (35..=38).contains(&x)),
        "the caret followed the new character: {columns:?}"
    );
}

#[test]
fn a_contenteditable_range_paints_between_its_carets() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <div id='e' contenteditable style='font-family:monospace;font-size:20px;line-height:24px'>abcdef</div>\
         </body></html>",
    );
    // The click puts the caret after `b`; two shift+rights select `cd`.
    page.click_at(27.0, 8.0);
    assert!(page.key("Shift+ArrowRight"));
    assert!(page.key("Shift+ArrowRight"));
    page.render();
    let paint = Paint::of(&page);
    let columns = paint.columns(SELECTION);
    assert!(
        !columns.is_empty(),
        "a selected range in an editable host must paint a band"
    );
    let (lo, hi) = (
        *columns.iter().min().unwrap(),
        *columns.iter().max().unwrap(),
    );
    let span = (hi + 1 - lo) as f32;
    assert!(
        (span - 24.1).abs() <= 2.0,
        "two 12 px glyphs are selected, not {span} px"
    );
    // A typed character replaces the range.
    assert!(page.key("X"), "the editable host must take the key");
    let text = page
        .run_script("document.getElementById('e').textContent")
        .expect("text")
        .to_string();
    assert_eq!(text, "abXef", "the character replaces the selected range");
}

#[test]
fn a_selection_band_is_painted_between_its_end_points() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <input id='i' value='abcdef' \
            style='font-family:monospace;font-size:20px;line-height:24px;width:200px;height:24px;padding:0;border:0'>\
         </body></html>",
    );
    page.click_at(10.0, 10.0);
    page.run_script(
        "let i = document.getElementById('i'); \
         i.focus(); i.setSelectionRange(1, 4);",
    )
    .expect("selection");
    page.render();
    let paint = Paint::of(&page);
    let columns = paint.columns(SELECTION);
    assert!(
        !columns.is_empty(),
        "a selected range must paint a band behind its glyphs"
    );
    let (lo, hi) = (
        *columns.iter().min().unwrap(),
        *columns.iter().max().unwrap(),
    );
    let span = (hi + 1 - lo) as f32;
    assert!(
        (span - 36.1).abs() <= 2.0,
        "three 12 px glyphs are selected, not {span} px"
    );
    // Behind the glyphs: the band is selection colour where no glyph covers it,
    // so its pixels fill most of one 20 px line but the glyphs cover the rest.
    let filled = paint.count(SELECTION) as f32 / span;
    assert!(
        (8.0..=20.0).contains(&filled),
        "the band is one line tall (20 px) with the glyphs over it: {filled} px of colour per column"
    );
}
