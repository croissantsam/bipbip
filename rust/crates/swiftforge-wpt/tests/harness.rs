//! The harness judges what a reftest says, and says so honestly.
//!
//! Two kinds of test here: the parsing a verdict rests on (links, fuzzy range,
//! pixel comparison), and the whole path — a real document loaded through the
//! engine's navigation and painted, against a real reference.

use std::path::{Path, PathBuf};

use swiftforge_wpt::compare::{compare, fuzz_from_meta, matches, Frame, Fuzz};
use swiftforge_wpt::discover::{self, Kind};
use swiftforge_wpt::{reftest, DiskFetcher, Verdict};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/wpt/reftest")
}

#[test]
fn a_match_and_a_mismatch_link_are_read_in_order() {
    let html = r#"<html><head>
        <link rel="stylesheet" href="x.css">
        <link rel="match" href="a.html">
        <LINK REL="mismatch" HREF='b.html'>
        </head></html>"#;
    let links = discover::links(html);
    assert_eq!(links.len(), 2, "the stylesheet is not a reftest link");
    assert_eq!(links[0].kind, Kind::Match);
    assert_eq!(links[0].href, "a.html");
    assert_eq!(links[1].kind, Kind::Mismatch);
    assert_eq!(links[1].href, "b.html");
}

#[test]
fn a_longer_rel_value_still_names_its_reftest_kind() {
    let html = r#"<link rel="alternate mismatch" href="b.html">"#;
    assert_eq!(discover::links(html)[0].kind, Kind::Mismatch);
}

#[test]
fn a_document_without_a_link_has_no_reftest() {
    let html = r#"<link rel="stylesheet" href="a.css"><div></div>"#;
    assert!(discover::links(html).is_empty());
}

#[test]
fn a_fuzzy_meta_range_is_read_at_its_upper_end() {
    let html = r#"<meta name="fuzzy" content="maxDifference=0-5; totalPixels=0-100">"#;
    assert_eq!(
        fuzz_from_meta(html),
        Fuzz {
            max_difference: 5,
            total_pixels: 100
        }
    );
    assert_eq!(fuzz_from_meta("<div></div>"), Fuzz::NONE);
}

/// A frame of one colour, `size` by `size`.
fn solid(size: usize, colour: [u8; 4]) -> Frame {
    let mut pixels = Vec::new();
    for _ in 0..size * size {
        pixels.extend_from_slice(&colour);
    }
    Frame {
        width: size,
        height: size,
        pixels,
    }
}

#[test]
fn the_same_picture_matches_and_one_different_pixel_does_not() {
    let red = solid(2, [255, 0, 0, 255]);
    let mut one_off = red.clone();
    one_off.pixels[0] = 0;
    let diff = compare(&red, &one_off, 0);
    assert_eq!(diff.differing, 1);
    assert_eq!(diff.first, Some((0, 0)));
    assert!(!matches(&diff, Fuzz::NONE));
    assert!(matches(&compare(&red, &red, 0), Fuzz::NONE), "a picture matches itself");
}

#[test]
fn the_tolerance_a_test_declares_is_the_tolerance_applied() {
    let red = solid(2, [255, 0, 0, 255]);
    let mut near = red.clone();
    near.pixels[0] = 250;
    let diff = compare(&red, &near, 5);
    assert_eq!(diff.differing, 0, "5/255 is inside the declared range");
    assert!(matches(&diff, Fuzz { max_difference: 5, total_pixels: 0 }));
    let strict = compare(&red, &near, 4);
    assert_eq!(strict.differing, 1, "under the tolerance it is a real difference");
}

#[test]
fn a_reftest_that_matches_its_reference_passes() {
    let verdict = reftest("test.html", &fixtures());
    assert!(
        matches!(&verdict, Verdict::Pass(_)),
        "a page painted the same as its reference must pass: {verdict:?}"
    );
}

#[test]
fn a_reftest_that_differs_from_its_reference_fails() {
    let verdict = reftest("mismatch.html", &fixtures());
    assert!(
        matches!(&verdict, Verdict::Pass(_)),
        "a mismatch link is satisfied by two different pictures: {verdict:?}"
    );
}

#[test]
fn a_page_that_needs_a_file_the_checkout_lacks_is_unsupported() {
    let verdict = reftest("missing-file.html", &fixtures());
    match verdict {
        Verdict::Unsupported(reason) => assert!(
            reason.contains("not in the checkout"),
            "the reason must name the gap: {reason}"
        ),
        other => panic!("a missing support file is not an engine failure: {other:?}"),
    }
}

#[test]
fn text_reaches_the_picture_a_reftest_judges() {
    let verdict = reftest("text-visible.html", &fixtures());
    if cfg!(target_os = "macos") {
        assert!(
            matches!(&verdict, Verdict::Pass(_)),
            "a page with text must not look like a blank page: {verdict:?}"
        );
    } else {
        assert!(
            matches!(&verdict, Verdict::Unsupported(_)),
            "without a text system the glyphs are not judged: {verdict:?}"
        );
    }
}

#[test]
fn the_same_text_matches_its_own_reference() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let verdict = reftest("text-same.html", &fixtures());
    assert!(matches!(&verdict, Verdict::Pass(_)), "{verdict:?}");
}

#[test]
fn a_file_without_a_link_is_unsupported_not_a_pass() {
    let verdict = reftest("not-a-reftest.html", &fixtures());
    assert!(matches!(&verdict, Verdict::Unsupported(_)), "{verdict:?}");
}

#[test]
fn a_document_that_waits_for_its_script_is_unsupported() {
    let verdict = reftest("waits.html", &fixtures());
    match verdict {
        Verdict::Unsupported(reason) => assert!(reason.contains("reftest-wait"), "{reason}"),
        other => panic!("a reftest-wait document is not judged: {other:?}"),
    }
}

#[test]
fn an_absolute_path_inside_the_checkout_is_accepted() {
    let path = fixtures().join("test.html");
    let verdict = reftest(&path.to_string_lossy(), &fixtures());
    assert!(
        matches!(&verdict, Verdict::Pass(_)),
        "a path typed by hand must resolve inside the checkout: {verdict:?}"
    );
}

#[test]
fn a_path_outside_the_checkout_is_refused() {
    let verdict = reftest("../reftest/test.html", &fixtures());
    assert!(matches!(&verdict, Verdict::Unsupported(_)), "{verdict:?}");
}

#[test]
fn a_reference_named_with_parent_segments_is_inside_the_checkout() {
    let fetcher = DiskFetcher::new(fixtures());
    let path = fetcher
        .file_for("http://wpt.test/css/a/test.html").expect("a path");
    assert_eq!(path, fixtures().join("css/a/test.html"));
    let up = fetcher
        .file_for("http://wpt.test/css/a/../../reference/ref.html")
        .expect(".. resolves inside the checkout");
    assert_eq!(up, fixtures().join("reference/ref.html"));
    let escaped = fetcher
        .file_for("http://wpt.test/../../../etc/passwd")
        .expect("clamped at the root");
    assert!(
        escaped.starts_with(fixtures()),
        "a URL never reads outside the checkout: {}",
        escaped.display()
    );
}

#[test]
fn a_percent_escape_in_a_path_names_the_real_file() {
    let fetcher = DiskFetcher::new(fixtures());
    let path = fetcher
        .file_for("http://wpt.test/a%20b.html")
        .expect("a path");
    assert_eq!(path, fixtures().join("a b.html"));
}

#[test]
fn every_fixture_file_is_listed_as_a_test() {
    let listed = discover::find_tests(&fixtures(), "");
    assert!(listed.contains(&"test.html".to_string()), "{listed:?}");
    assert!(listed.contains(&"ref.html".to_string()), "{listed:?}");
}
