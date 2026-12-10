//! Why: a frame must reuse the styles of a subtree nothing changed, and must
//! still re-match the branch that did change. The cascade's counters are the
//! only way to see the difference from outside.

use std::collections::HashMap;

use swiftforge_css::{
    context_hash, last_match_counts, parse_stylesheet, set_cascade_timing_enabled, MediaContext,
    StyleCache,
};

fn context(media: &MediaContext) -> u64 {
    context_hash(media, None, None, true, 1, 0.0)
}

/// The document's own counter: attribute writes and structural changes, no text.
fn signature(doc: &swiftforge_dom::Document) -> u64 {
    doc.style_revision()
}

/// A page with a real stylesheet: 400 elements against 150 rules.
fn ruled_page() -> swiftforge_dom::Document {
    let mut html = String::from("<style>");
    for i in 0..150u32 {
        html.push_str(&format!(".k{i} {{ color: #{:02x}{:02x}{:02x}; margin: 1px }}\n", i % 200, (i * 3) % 200, (i * 7) % 200));
    }
    html.push_str("</style><body>");
    for i in 0..400u32 {
        html.push_str(&format!("<div class='k{}'>row {i}</div>", i % 150));
    }
    html.push_str("</body>");
    swiftforge_html::parse(&html)
}

fn ms(f: impl FnOnce()) -> f64 {
    let started = std::time::Instant::now();
    f();
    started.elapsed().as_secs_f64() * 1000.0
}

/// Why: the point of the cache is that a text-only frame costs nothing. This
/// measures the cascade alone — the frame adds layout and paint on top — and
/// pins that a hit is cheaper than a miss by a wide margin, so a regression in
/// the cache shows up as a failing test, not as a slow page.
#[test]
fn a_cache_hit_costs_a_fraction_of_a_full_cascade() {
    let doc = ruled_page();
    let sheet = parse_stylesheet("");
    let media = MediaContext::screen(800.0, 600.0);
    let ctx = context(&media);
    let mut cache = StyleCache::default();
    // Warm every allocation the first cascade makes, then measure.
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let mut full = Vec::new();
    let mut hit = Vec::new();
    for _ in 0..20 {
        full.push(ms(|| {
            cache.clear();
            cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
        }));
        hit.push(ms(|| {
            cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
        }));
    }
    // What dropping last frame's map costs, measured on its own: a frame that
    // misses pays this, and the page's stage now includes it.
    let mut drops = Vec::new();
    for _ in 0..20 {
        cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
        drops.push(ms(|| cache.clear()));
    }
    full.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    hit.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    drops.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    let full_median = full[full.len() / 2];
    let hit_median = hit[hit.len() / 2];
    let drop_median = drops[drops.len() / 2];
    println!(
        "cascade full {full_median:.3} ms | cache hit {hit_median:.3} ms | dropping the map {drop_median:.3} ms"
    );
    assert!(
        hit_median * 4.0 < full_median,
        "a hit ({hit_median:.3} ms) is not much cheaper than a miss ({full_median:.3} ms)"
    );
}

#[test]
fn an_unchanged_document_matches_no_rule_on_the_second_frame() {
    let doc = swiftforge_html::parse("<div class='a'><p>x</p></div>");
    let sheet = parse_stylesheet(".a { color: red } p { color: blue }");
    let media = MediaContext::screen(800.0, 600.0);
    let ctx = context(&media);
    let mut cache = StyleCache::default();
    set_cascade_timing_enabled(true);
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let first = last_match_counts();
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let second = last_match_counts();
    set_cascade_timing_enabled(false);
    assert!(first.0 > 0, "the first frame matched nothing");
    assert_eq!(second, (0, 0), "the second frame re-matched rules");
    assert!(!cache.styles().is_empty(), "a style went missing");
}

#[test]
fn a_text_update_keeps_every_style() {
    let mut doc = swiftforge_html::parse("<body><p>one</p></body>");
    let sheet = parse_stylesheet("p { color: red }");
    let media = MediaContext::screen(800.0, 600.0);
    let ctx = context(&media);
    let mut cache = StyleCache::default();
    set_cascade_timing_enabled(true);
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let first = last_match_counts().0;
    let text = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&i| doc.node(i).text().is_some())
        .expect("the text node");
    // Same attributes, new text: no selector can tell, so nothing re-matches.
    doc.node_mut(text).set_text("two".to_string());
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let after = last_match_counts().0;
    set_cascade_timing_enabled(false);
    assert!(first > 0, "the first frame matched nothing");
    assert_eq!(after, 0, "a text update re-matched {after} rules");
}

#[test]
fn an_attribute_update_restyles_the_document() {
    let mut doc = swiftforge_html::parse("<body><p class='a'>one</p></body>");
    let sheet = parse_stylesheet(".a { color: red } p { color: blue }");
    let media = MediaContext::screen(800.0, 600.0);
    let ctx = context(&media);
    let mut cache = StyleCache::default();
    set_cascade_timing_enabled(true);
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let paragraph = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&i| doc.node(i).tag() == Some("p"))
        .expect("the paragraph");
    doc.node_mut(paragraph)
        .attributes_mut()
        .set("class".to_string(), "b".to_string());
    cache.refresh(&doc, &sheet, &media, &HashMap::new(), ctx, signature(&doc), true);
    let after = last_match_counts().0;
    set_cascade_timing_enabled(false);
    assert!(after > 0, "a class change re-matched no rule");
    let color = format!(
        "{:?}",
        cache.styles().get(&paragraph).and_then(|s| s.get("color"))
    );
    // `.a` no longer matches and `p` does: the change reached the cascade.
    assert_eq!(color, "Some(NamedColor(Blue))", "the new class did not reach the style");
}
