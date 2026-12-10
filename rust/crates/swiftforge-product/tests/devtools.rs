//! The dev tools DOM panel lists the page's elements in tree order.

use swiftforge_product::devtools::dom_snapshot;
use swiftforge_page::{InteractivePage, Viewport};

#[test]
fn the_dom_snapshot_lists_nodes_in_tree_order() {
    let mut page = InteractivePage::new(
        "<html><body>\
         <div id='a' class='card'><span>one</span></div>\
         <div id='b'><em>two</em></div>\
         </body></html>",
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.render();

    let snapshot = dom_snapshot(&page);
    let listing: Vec<(usize, &str, Option<&str>)> = snapshot
        .iter()
        .map(|n| (n.depth, n.tag.as_str(), n.id.as_deref()))
        .collect();
    assert_eq!(
        listing,
        vec![
            (0, "html", None),
            (1, "head", None),
            (1, "body", None),
            (2, "div", Some("a")),
            (3, "span", None),
            (2, "div", Some("b")),
            (3, "em", None),
        ],
        "a pre-order walk, each node with its depth"
    );
    assert_eq!(snapshot[3].class.as_deref(), Some("card"));
}
