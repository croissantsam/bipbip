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

#[test]
fn calc_and_clamp() {
    use swiftforge_css::Value;
    assert_eq!(Value::Raw("calc(100% - 20px)".into()).to_px(16.0, 200.0), 180.0);
    assert_eq!(Value::Raw("calc(10px + 5px)".into()).to_px(16.0, 200.0), 15.0);
    assert_eq!(Value::Raw("clamp(10px, 50px, 100px)".into()).to_px(16.0, 200.0), 50.0);
    assert_eq!(Value::Raw("clamp(10px, 5px, 100px)".into()).to_px(16.0, 200.0), 10.0);
}

#[test]
fn color_mix_blends() {
    use swiftforge_css::Value;
    let v = Value::Raw("color-mix(in srgb, red, blue)".into());
    assert_eq!(v.to_rgb(), Some((128, 0, 128)));
}

#[test]
fn nesting_descendant() {
    let doc = swiftforge_html::parse("<div class='a'><span class='b'>x</span></div>");
    let sheet = parse_stylesheet(".a { .b { color: green } }");
    let styles = cascade(&doc, &sheet);
    let b = doc.descendants(doc.root()).into_iter().find(|&i| doc.node(i).attributes().get("class")==Some("b")).unwrap();
    assert_eq!(format!("{:?}", styles.get(&b).unwrap().get("color")), "Some(NamedColor(Green))");
}
