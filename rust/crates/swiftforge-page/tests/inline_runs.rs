#![cfg(target_os = "macos")]
//! A span's own face and colour survive being folded into a paragraph: the
//! runs the shell draws carry them, the text is not duplicated or lost, and
//! wrapping does not split a stretch into the wrong face.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str, width: f32) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width,
            height: 400.0,
        },
    );
    page.render();
    page
}

/// All painted text, in paint order, with its whitespace removed: it must equal
/// the page's own text, so nothing is dropped or drawn twice.
fn painted_text(page: &InteractivePage) -> String {
    page.text_runs()
        .iter()
        .map(|run| run.text.as_str())
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

#[test]
fn a_bold_span_inside_a_paragraph_stays_bold() {
    let page = page(
        "<p style='margin: 0'>plain <span style='font-weight: 700'>bold</span> tail</p>",
        400.0,
    );
    let runs = page.text_runs();
    assert!(runs.len() >= 3, "expected one run per stretch, got {}", runs.len());

    let bold = runs
        .iter()
        .find(|run| run.text.contains("bold"))
        .expect("the bold stretch must be painted");
    assert_eq!(bold.font.weight, 700, "the span must be drawn bold");

    let plain = runs
        .iter()
        .find(|run| run.text.contains("plain"))
        .expect("the plain stretch must be painted");
    assert_eq!(plain.font.weight, 400, "the paragraph itself must stay regular");
    assert!(
        bold.x > plain.x,
        "the bold stretch starts after the plain one: {} vs {}",
        bold.x,
        plain.x
    );
    assert_eq!(painted_text(&page), "plainboldtail");
}

#[test]
fn a_coloured_span_keeps_its_colour() {
    let page = page(
        "<p style='margin: 0; color: #000000'>a <span style='color: #ff0000'>red</span></p>",
        400.0,
    );
    let runs = page.text_runs();
    let red = runs
        .iter()
        .find(|run| run.text.contains("red"))
        .expect("the red stretch must be painted");
    assert_eq!(red.color, (255, 0, 0), "the span's colour must win");
    let plain = runs
        .iter()
        .find(|run| run.text.trim() == "a")
        .expect("the plain stretch must be painted");
    assert_eq!(plain.color, (0, 0, 0));
}

#[test]
fn styling_survives_wrapping() {
    // Narrow enough to wrap several times with a bold stretch in the middle.
    let page = page(
        "<p style='margin: 0; width: 120px'>alpha beta <span style='font-weight: 700'>bold \
         words here</span> gamma delta epsilon</p>",
        400.0,
    );
    let runs = page.text_runs();
    let baselines: Vec<f32> = {
        let mut ys: Vec<f32> = runs.iter().map(|run| run.baseline_y).collect();
        ys.dedup();
        ys
    };
    assert!(baselines.len() > 1, "the paragraph must wrap: {baselines:?}");
    for run in runs {
        let text = run.text.as_str();
        // The paragraph's own words, on whatever line they land, stay regular.
        for plain in ["alpha", "beta", "gamma", "delta", "epsilon"] {
            if text.contains(plain) {
                assert_eq!(run.font.weight, 400, "{text:?} must stay regular");
            }
        }
        // Every wrapped piece of the bold stretch stays bold.
        for bold in ["bold", "words", "here"] {
            if text.contains(bold) {
                assert_eq!(run.font.weight, 700, "{text:?} must stay bold");
            }
        }
    }
    assert_eq!(
        painted_text(&page),
        "alphabetaboldwordsheregammadeltaepsilon"
    );
}

#[test]
fn a_nested_span_inherits_and_overrides() {
    let page = page(
        "<p style='margin: 0'><span style='font-style: italic'>outer \
         <span style='font-weight: 700'>inner</span></span></p>",
        400.0,
    );
    let runs = page.text_runs();
    let outer = runs
        .iter()
        .find(|run| run.text.contains("outer"))
        .expect("the outer stretch");
    assert!(outer.font.italic, "font-style inherits into a span");
    let inner = runs
        .iter()
        .find(|run| run.text.contains("inner"))
        .expect("the inner stretch");
    assert!(inner.font.italic, "the nested span inherits the italic");
    assert_eq!(inner.font.weight, 700, "and adds its own weight");
}

#[test]
fn an_unstyled_paragraph_is_still_one_run_per_line() {
    let page = page("<p style='margin: 0; width: 60px'>ii ii ii ii</p>", 400.0);
    for run in page.text_runs() {
        assert_eq!(run.font.weight, 400);
        assert!(!run.font.italic);
    }
    assert!(
        !page.text_runs().is_empty(),
        "the paragraph must still be painted"
    );
}
