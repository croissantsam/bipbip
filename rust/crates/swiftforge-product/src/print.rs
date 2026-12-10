//! Printing: the page as a PDF, from the text the page paints.
//!
//! The PDF is written here, not drawn by the shell, so a printed page goes
//! through the same engine path as everything else: the runs come from the last
//! frame (the host shapes no text of its own), and one PDF page box is the
//! viewport the page was laid out in.
//!
//! Printing is a layout of its own, as in a browser. The screen frame holds only
//! the text that was painted on screen, so the document is laid out again at the
//! height it needs (bounded by `MAX_PAGES`), every page is cut from that layout
//! at the screen viewport's height, and the screen viewport is restored before
//! the call returns.
//!
//! A document taller than one box is cut into pages in view order: page `i`
//! carries the runs whose baseline falls in `[i × height, (i + 1) × height)` of
//! the document, moved up by `i × height`. Every page has its own content
//! stream, so a reader's app can print or save one part.
//!
//! Limits, stated rather than hidden: the page's text is set in a standard
//! Helvetica face (the run's own family is not embedded), and a character
//! outside Latin-1 prints as `?`. Images, rules and backgrounds are not drawn:
//! this is a text page, and the row in `docs/standards/parity.md` says so.

use std::fmt::Write as _;

use swiftforge_page::{InteractivePage, Viewport};

/// The most pages one document prints on. A page of an absurd height is laid out
/// only as far as this many boxes and the rest is not printed, rather than
/// writing a file that takes minutes to open.
pub const MAX_PAGES: usize = 100;

/// The page as PDF bytes.
///
/// `page` is borrowed mutably because a print run lays the document out again at
/// its own height and then puts the screen viewport back. Nothing else about the
/// page changes: the document, its scripts and its scroll offset are untouched.
pub fn pdf(page: &mut InteractivePage) -> Vec<u8> {
    let screen = page.viewport();
    let width = screen.width.max(1.0);
    let height = screen.height.max(1.0);

    // The height the document needs. The screen frame only carries the runs it
    // painted, so a long document must be laid out again to have text further
    // down at all; `content_height` is its own measured height.
    let needed = page.content_height().max(height);
    let print_height = needed.min(height * MAX_PAGES as f32);
    let relaid = print_height > height + 0.5;
    if relaid {
        page.set_viewport(Viewport {
            width: screen.width,
            height: print_height,
        });
        page.render();
    }

    let bytes = build(page, width, height);

    if relaid {
        page.set_viewport(screen);
        page.render();
    }
    bytes
}

/// The PDF for a page already laid out at the height it needs.
fn build(page: &InteractivePage, width: f32, height: f32) -> Vec<u8> {

    // How far the painted text reaches, from the runs themselves: the lowest
    // baseline plus a descent's worth of space, since a run carries no descent.
    let bottom = page
        .text_runs()
        .iter()
        .map(|run| run.baseline_y + run.font_size * 0.25)
        .fold(0.0_f32, f32::max);
    let pages = ((bottom / height).ceil() as usize).clamp(1, MAX_PAGES);

    // One content stream per page. The text matrix measures from the bottom-left
    // of a PDF page and the engine from the top-left, so a baseline is flipped
    // by the page height, and by the page's own start within the document.
    let mut streams: Vec<String> = Vec::with_capacity(pages);
    for index in 0..pages {
        let start = index as f32 * height;
        let mut content = String::new();
        for run in page.text_runs() {
            if run.baseline_y < start || run.baseline_y >= start + height {
                continue;
            }
            let text = pdf_text(&run.text);
            if text.is_empty() {
                continue;
            }
            let _ = write!(
                content,
                "BT /F1 {:.2} Tf 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
                run.font_size,
                run.x,
                height - (run.baseline_y - start),
                text
            );
        }
        streams.push(content);
    }

    // Object numbers: 1 catalog, 2 pages tree, then one page object per page,
    // then one content stream per page, then the font.
    let page_id = |index: usize| 3 + index;
    let contents_id = |index: usize| 3 + pages + index;
    let font_id = 3 + pages * 2;

    let mut objects: Vec<String> = Vec::with_capacity(2 + pages * 2 + 1);
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_string());
    let kids = (0..pages)
        .map(|index| format!("{} 0 R", page_id(index)))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(format!(
        "<< /Type /Pages /Kids [{kids}] /Count {pages} >>"
    ));
    for index in 0..pages {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width:.2} {height:.2}] \
             /Resources << /Font << /F1 {font_id} 0 R >> >> /Contents {} 0 R >>",
            contents_id(index)
        ));
    }
    for content in &streams {
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}endstream",
            content.len(),
            content
        ));
    }
    objects.push(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    );

    let mut out = String::from("%PDF-1.7\n%\u{00e2}\u{00e3}\u{00cf}\u{00d3}\n");
    // Byte offset of each object, for the cross-reference table.
    let mut offsets: Vec<usize> = Vec::with_capacity(objects.len());
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        let _ = write!(out, "{} 0 obj\n{}\nendobj\n", index + 1, body);
    }
    let xref = out.len();
    let _ = write!(out, "xref\n0 {}\n", objects.len() + 1);
    out.push_str("0000000000 65535 f \n");
    for offset in &offsets {
        let _ = writeln!(out, "{offset:010} 00000 n ");
    }
    let _ = write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    );
    out.into_bytes()
}

/// A run's text as a PDF string: the three characters that end or escape a
/// literal string are escaped, Latin-1 goes through as its own byte, and
/// anything else becomes `?` rather than a broken glyph.
fn pdf_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\n' | '\r' | '\t' => out.push(' '),
            ch if (ch as u32) <= 0xff => out.push(ch),
            _ => out.push('?'),
        }
    }
    out
}
