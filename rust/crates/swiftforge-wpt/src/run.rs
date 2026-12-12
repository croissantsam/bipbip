//! Load a reftest, paint it, and answer one verdict.
//!
//! Both documents go through `swiftforge_page`'s navigation and frame path: the
//! test as a real URL, its stylesheets and support files fetched from the
//! checkout, its scripts run, its frame laid out and rasterised. The harness
//! adds nothing to the page and takes nothing out.

use std::path::Path;

use swiftforge_page::{navigate_with_options, NavigateOptions, Viewport};
use swiftforge_text::{draw_runs, RunToDraw};

use crate::compare::{compare, fuzz_from_meta, matches, Frame};
use crate::discover::{self, Kind};
use crate::fetch::{DiskFetcher, ORIGIN};

/// The reftest viewport WPT defines: 800 by 600 CSS pixels.
pub const DEFAULT_WIDTH: f32 = 800.0;
pub const DEFAULT_HEIGHT: f32 = 600.0;

/// The viewport a reftest is painted at.
pub fn viewport() -> Viewport {
    Viewport {
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
    }
}

/// What one file turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The picture matched every reference its links named.
    Pass(String),
    /// The picture did not match, or the page could not be painted.
    Fail(String),
    /// The file is not something this harness can judge. Not a pass.
    Unsupported(String),
}

impl Verdict {
    /// The one line the driver reads: `PASS|FAIL|UNSUPPORTED<TAB>detail`.
    pub fn line(&self) -> String {
        let (kind, detail) = match self {
            Verdict::Pass(detail) => ("PASS", detail),
            Verdict::Fail(detail) => ("FAIL", detail),
            Verdict::Unsupported(detail) => ("UNSUPPORTED", detail),
        };
        format!("{kind}\t{}", one_line(detail))
    }
}

/// Tabs and newlines would break the driver's one-line record.
fn one_line(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

/// Judge one reftest of the checkout rooted at `root`.
pub fn reftest(relative: &str, root: &Path) -> Verdict {
    let Some(path) = discover::inside(root, relative) else {
        return Verdict::Unsupported(format!("outside the checkout: {relative}"));
    };
    // The URL is built from the path inside the checkout, whether the caller
    // named the file relative to it or absolutely.
    let Ok(relative) = path.strip_prefix(root) else {
        return Verdict::Unsupported(format!("outside the checkout: {relative}"));
    };
    let relative = relative.to_string_lossy().replace('\\', "/");
    // Lossy on purpose: a checkout holds a few pages in UTF-16, and the links
    // are not what those pages are about. The engine still gets their real
    // bytes through the fetcher, which decodes the charset it is told.
    let Ok(bytes) = std::fs::read(&path) else {
        return Verdict::Unsupported(format!("cannot read {relative}"));
    };
    let html = String::from_utf8_lossy(&bytes).to_string();
    let links = discover::links(&html);
    if links.is_empty() {
        return Verdict::Unsupported("no rel=match or rel=mismatch link".to_string());
    }
    // `reftest-wait` means the page must stay unpainted until its own script
    // says it is ready, which needs frame pumping this runner does not do.
    // Judging the picture anyway would judge the wrong frame.
    if html.to_ascii_lowercase().contains("reftest-wait") {
        return Verdict::Unsupported("waits for a script (reftest-wait)".to_string());
    }
    let fuzz = fuzz_from_meta(&html);
    let test = match render(&format!("{ORIGIN}/{relative}"), root) {
        Ok(frame) => frame,
        Err(error) => return not_painted("the test page", error),
    };
    let mut checked = Vec::new();
    for link in &links {
        let reference_url = resolve(&format!("{ORIGIN}/{relative}"), &link.href);
        let reference = match render(&reference_url, root) {
            Ok(frame) => frame,
            Err(error) => {
                return not_painted(&format!("the reference {}", link.href), error);
            }
        };
        if test.width != reference.width || test.height != reference.height {
            return Verdict::Fail(format!(
                "{} is {}x{} and the test is {}x{}",
                link.href, reference.width, reference.height, test.width, test.height
            ));
        }
        let diff = compare(&reference, &test, fuzz.max_difference);
        let same = matches(&diff, fuzz);
        let wanted = match link.kind {
            Kind::Match => same,
            Kind::Mismatch => !same,
        };
        if !wanted {
            let how = match link.kind {
                Kind::Match => "differs from",
                Kind::Mismatch => "should differ from",
            };
            return Verdict::Fail(format!(
                "{how} {}: {} pixels differ (max channel {}, first at {:?})",
                link.href, diff.differing, diff.max_channel, diff.first
            ));
        }
        checked.push(format!(
            "{}{}",
            match link.kind {
                Kind::Match => "matches ",
                Kind::Mismatch => "differs from ",
            },
            link.href
        ));
    }
    Verdict::Pass(checked.join(", "))
}

/// Why a page has no picture to judge.
#[derive(Debug)]
enum PaintError {
    /// The page itself went wrong: the engine could not load or run it.
    Failed(String),
    /// This target has no text system, so a frame with text has no glyphs in
    /// it. A picture without glyphs is not the picture the test asks about.
    NoTextRasterizer,
}

/// The verdict for a page that did not paint.
///
/// A file the checkout does not hold is not the engine's fault and not this
/// test's either: the run cannot judge it, so it is unsupported and says which
/// file is missing. Anything else — a script error, a transport error inside
/// the page — is a real failure of the page as the test wrote it.
fn not_painted(what: &str, error: PaintError) -> Verdict {
    let detail = match error {
        PaintError::Failed(detail) => detail,
        PaintError::NoTextRasterizer => {
            return Verdict::Unsupported(
                "this target has no text rasterizer, so glyphs are not judged".to_string(),
            )
        }
    };
    match detail
        .split("; ")
        .find(|part| part.contains("No such file or directory"))
    {
        Some(part) => {
            let url = part.split(": transport error").next().unwrap_or(part).trim();
            Verdict::Unsupported(format!(
                "a file the page needs is not in the checkout: {url}"
            ))
        }
        None => Verdict::Fail(format!("{what} did not paint: {detail}")),
    }
}

/// Resolve `href` against `base`, as a document's URL would.
fn resolve(base: &str, href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    if href.starts_with('/') {
        return format!("{ORIGIN}{href}");
    }
    let dir = base.rsplit_once('/').map(|(head, _)| head).unwrap_or(ORIGIN);
    format!("{dir}/{href}")
}

/// Load `url` and paint one frame, at the reftest viewport.
///
/// The engine's rasterizer paints boxes, gradients and images. A reftest is a
/// picture of a page, so the frame's own text runs — the ones the shell draws
/// with CoreText — are drawn here too, with the font layout measured.
fn render(url: &str, root: &Path) -> Result<Frame, PaintError> {
    let fetcher = DiskFetcher::new(root);
    let options = NavigateOptions {
        cache: None,
        ..Default::default()
    };
    let (mut page, report) = navigate_with_options(&fetcher, url, viewport(), options)
        .map_err(|error| PaintError::Failed(error))?;
    // A subresource that did not load means the engine painted a page the test
    // did not ask for, and neither verdict would be about the test.
    if !report.failed.is_empty() {
        return Err(PaintError::Failed(format!(
            "load or script failures: {}",
            report.failed.join("; ")
        )));
    }
    let mut frame = {
        let canvas = page.render();
        Frame {
            width: canvas.width,
            height: canvas.height,
            pixels: canvas.pixels.clone(),
        }
    };
    let runs: Vec<RunToDraw<'_>> = page
        .text_runs()
        .iter()
        .map(|run| RunToDraw {
            text: &run.text,
            font: &run.font,
            size: run.font_size,
            letter_spacing: run.letter_spacing,
            color: run.color,
            x: run.x,
            baseline_y: run.baseline_y,
        })
        .collect();
    if !draw_runs(frame.width, frame.height, &mut frame.pixels, &runs) {
        return Err(PaintError::NoTextRasterizer);
    }
    Ok(frame)
}
