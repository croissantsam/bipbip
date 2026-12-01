use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::Document;
fn style_for(html: &str, css: &str) -> (Document, swiftforge_css::ComputedStyle) {
    let doc = swiftforge_html::parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    let id = doc.descendants(doc.root()).into_iter().find(|&i| doc.node(i).tag()==Some("div")).unwrap();
    (doc, styles.get(&id).unwrap().clone())
}
#[test]
fn important_wins() {
    let (_d, s) = style_for("<div class='x'>a</div>", ".x{color:red;color:blue !important}");
    assert_eq!(format!("{:?}", s.get("color")), "Some(NamedColor(Blue))");
}
#[test]
fn nth_child_matches() {
    let doc = swiftforge_html::parse("<div><span class='a'>1</span><span class='b'>2</span></div>");
    let sheet = parse_stylesheet(".b:nth-child(2){color:green}");
    let styles = cascade(&doc, &sheet);
    let span = doc.descendants(doc.root()).into_iter().find(|&i| doc.node(i).attributes().get("class")==Some("b")).unwrap();
    assert_eq!(format!("{:?}", styles.get(&span).unwrap().get("color")), "Some(NamedColor(Green))");
}
