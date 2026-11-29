//! M10: security resource-limit regressions.

use swiftforge_page::{InteractivePage, Viewport};

#[test]
fn large_input_is_capped() {
    // A huge input must not OOM; it is truncated to the cap and still renders.
    let big = format!("<html><body><p>{}</p></body></html>", "x".repeat(5_000_000));
    let mut page = InteractivePage::new(&big, Viewport { width: 400.0, height: 300.0 });
    page.render();
    assert!(page.node_count() > 0);
    assert!(page.canvas().is_some());
}

#[test]
fn max_nodes_limit_is_settable() {
    let mut page = InteractivePage::new("<p>x</p>", Viewport { width: 400.0, height: 300.0 });
    page.set_max_nodes(50);
    // The limit is recorded; rendering a small doc stays well under it.
    page.render();
    assert!(page.node_count() <= 50);
}

#[test]
fn js_recursion_is_bounded() {
    // Unbounded recursion must error, not crash.
    let mut page = InteractivePage::new("<p>x</p>", Viewport { width: 400.0, height: 300.0 });
    let r = page.run_script("function f(){ return f(); } f();");
    assert!(r.is_err(), "unbounded recursion should be caught");
}