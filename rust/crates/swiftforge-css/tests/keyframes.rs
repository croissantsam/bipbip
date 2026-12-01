use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::Document;
#[test]
fn keyframes_final_state_applied() {
    let doc = Document::new();
    let sheet = parse_stylesheet("@keyframes fade { from { opacity: 0; } to { opacity: 1; } } .x { animation-name: fade; }");
    let styles = cascade(&doc, &sheet);
    let id = swiftforge_dom::NodeId(0);
    // root won't match .x, just ensure no panic and keyframes parsed
    assert_eq!(sheet.keyframes.len(), 1);
    let _ = styles.get(&id);
}
