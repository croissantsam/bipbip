#![cfg(target_os = "macos")]
//! A scroll container is a box whose content is taller (or wider) than the box
//! and is scrolled inside it. Layout records the container and how far its
//! content overflows, so the page can scroll it without laying the document out
//! again. Scrolling itself — the wheel, `scrollTop`, the scrolled paint — is not
//! wired yet, so neither `auto` nor `scroll` clips its content here.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

/// The first box that asks for a scroll container.
fn scroll_container(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.is_scroll_container() {
        return Some(b);
    }
    b.children.iter().find_map(scroll_container)
}

#[test]
fn an_auto_overflow_box_is_a_scroll_container_with_the_extent_its_content_overflows_by() {
    // A 50px box holding 60px of content: the container stays 50px, and the
    // 10px the content reaches past it is what it would scroll.
    let root = layout(
        "<div style='width: 100px; height: 50px; overflow: auto'>\
         <div style='height: 30px'>a</div><div style='height: 30px'>b</div></div>",
    );
    let container = scroll_container(&root).expect("`overflow: auto` names a container");
    assert_eq!(container.rect.height, 50.0, "the box keeps its authored height");
    let (x, y) = container.scroll_extent();
    assert_eq!(x, 0.0, "nothing overflows sideways");
    assert_eq!(y, 10.0, "60px of content in a 50px box leaves 10px to scroll");
}

#[test]
fn overflow_scroll_is_a_scroll_container_even_when_nothing_overflows() {
    let root = layout("<div style='width: 100px; height: 50px; overflow: scroll'>x</div>");
    let block = scroll_container(&root).expect("`overflow: scroll` is a container by itself");
    assert_eq!(block.scroll_extent(), (0.0, 0.0), "and has nothing to scroll yet");
}

#[test]
fn overflow_visible_and_hidden_are_not_scroll_containers() {
    for value in ["visible", "hidden", "clip"] {
        let root = layout(&format!(
            "<div style='width: 100px; height: 50px; overflow: {value}'>x</div>"
        ));
        assert!(
            scroll_container(&root).is_none(),
            "`overflow: {value}` does not make a scroll container"
        );
    }
}

#[test]
fn a_tall_child_of_a_scroll_container_does_not_push_what_follows_it_down() {
    // The page does not move: the container is 50px tall, so the block after it
    // starts at 50, not below the 200px child it holds.
    let root = layout(
        "<div style='width: 100px; height: 50px; overflow: auto'>\
         <div style='height: 200px'>tall</div></div>\
         <div style='height: 20px'>after</div>",
    );
    let after = block_of(&root, "after").expect("the block after the container");
    let tall = block_of(&root, "tall").expect("the tall child");
    let container = scroll_container(&root).expect("the container");
    assert_eq!(tall.rect.height, 200.0, "the child keeps its height");
    assert_eq!(
        after.rect.y,
        container.rect.y + 50.0,
        "the next block follows the container's own 50px, not the child's 200px"
    );
}
