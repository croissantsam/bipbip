//! Printing: the page as a one-page PDF, from the text the page paints.
//!
//! The PDF is written here, not drawn by the shell, so a printed page goes
//! through the same engine path as everything else: the runs come from the last
//! frame (the host shapes no text of its own), and the page box is the viewport
//! the page was laid out in.
//!
//! Limits, stated rather than hidden: one page, the page's text in a standard
//! Helvetica face (the run's own family is not embedded), and a character
//! outside Latin-1 prints as `?`. Images, rules and backgrounds are not drawn:
//! this is a text page, and the row in `docs/standards/parity.md` says so.

use std::fmt::Write as _;

use crate::InteractivePage;

/// The page as PDF bytes.
pub fn pdf(page: &InteractivePage) -> Vec<u8> {
    let viewport = page.viewport();
    let width = viewport.width.max(1.0);
    let height = viewport.height.max(1.0);

    let mut content = String::new();
    for run in page.text_runs() {
        let text = pdf_text(&run.text);
        if text.is_empty() {
            continue;
        }
        // PDF measures from the bottom-left; the engine from the top-left, so
        // the baseline is flipped by the page height. The page is not scaled:
        // CSS pixels are points here, as 96 dpi printing would not be.
        let _ = write!(
            content,
            "BT /F1 {:.2} Tf 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
            run.font_size,
            run.x,
            height - run.baseline_y,
            text
        );
    }

    let mut objects: Vec<String> = Vec::with_capacity(5);
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_string());
    objects.push("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string());
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width:.2} {height:.2}] \
         /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
    ));
    objects.push(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    );
    objects.push(format!(
        "<< /Length {} >>\nstream\n{}endstream",
        content.len(),
        content
    ));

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
