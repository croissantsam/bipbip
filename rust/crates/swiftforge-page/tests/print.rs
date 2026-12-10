//! A printed page is a PDF with the page's text on it.
//!
//! Why: `⌘P` must produce a document a reader can open, not a screenshot. The
//! test opens the bytes the way a reader's app does — header, trailer, a
//! cross-reference table that points at real objects — and checks that the
//! heading and the body text are in it.

use swiftforge_page::print;
use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 600.0,
            height: 400.0,
        },
    );
    page.set_page_url("https://print.test/".to_string());
    page.render();
    page
}

/// The byte a `startxref` line names, read back out of the document.
fn startxref(bytes: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(bytes);
    let at = text.rfind("startxref")?;
    text[at..]
        .lines()
        .nth(1)?
        .trim()
        .parse::<usize>()
        .ok()
}

#[test]
fn a_printed_page_becomes_a_pdf_with_its_heading_text() {
    let page = page(
        "<html><body style='margin:0'>\
         <h1 style='margin:0'>Quarterly report</h1>\
         <p style='margin:0'>Revenue is up (again).</p>\
         </body></html>",
    );

    let bytes = print::pdf(&page);
    let text = String::from_utf8_lossy(&bytes).into_owned();

    assert!(text.starts_with("%PDF-1.7"), "a PDF header: {text:.80}");
    assert!(text.ends_with("%%EOF\n"), "a PDF ends with its trailer");
    assert!(
        text.contains("/MediaBox [0 0 600.00 400.00]"),
        "the page box is the viewport the page was laid out in"
    );
    let offset = startxref(&bytes).expect("a startxref offset");
    assert!(
        text[offset..].starts_with("xref"),
        "the cross-reference table is where the reader is told it is: {:?}",
        &text[offset..(offset + 20).min(text.len())]
    );
    assert!(
        text.contains("(Quarterly report) Tj"),
        "the heading is text in the PDF, not a picture"
    );
    assert!(
        text.contains("(Revenue is up \\(again\\).) Tj"),
        "a parenthesis in the page is escaped, not left to end the string"
    );
}

#[test]
fn a_printed_page_keeps_its_lines_apart() {
    let page = page(
        "<html><body style='margin:0'>\
         <p style='margin:0'>first line</p><p style='margin:0'>second line</p>\
         </body></html>",
    );
    let text = String::from_utf8_lossy(&print::pdf(&page)).into_owned();
    let first = text.find("(first line)").expect("the first line");
    let second = text.find("(second line)").expect("the second line");
    assert!(second > first, "the lines are written in reading order");
    // Each run is placed by its own baseline; the second line sits lower on the
    // page, which is a smaller PDF `y` because PDF measures from the bottom.
    let y_of = |at: usize| -> f32 {
        let before = &text[..at];
        let line = before.rsplit("1 0 0 1 ").next().unwrap_or("");
        // The text matrix is `x y Tm`, so the second token is the baseline.
        line.split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(f32::NAN)
    };
    let first_y = y_of(first);
    let second_y = y_of(second);
    assert!(
        second_y < first_y,
        "the second line's baseline is above it in PDF space: {second_y} vs {first_y}"
    );
}
