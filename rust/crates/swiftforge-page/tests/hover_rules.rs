//! `:hover` follows the pointer the embedder reports: the element under it and
//! its ancestors match, a change repaints, and leaving clears it.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://a.example/page.html".to_string());
    page.render();
    page
}

fn count(page: &InteractivePage, rgb: [u8; 3]) -> usize {
    let canvas = page.canvas().expect("canvas");
    canvas
        .pixels
        .chunks_exact(4)
        .filter(|px| px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2])
        .count()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

#[test]
fn the_element_under_the_pointer_matches_hover() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         div { width: 100px; height: 100px; background: #ff0000 }\
         div:hover { background: #00ff00 }\
         </style><div></div></body></html>",
    );
    assert!(count(&page, RED) > 4000, "the div starts red");

    assert!(page.set_hover_at(10.0, 10.0), "hover must ask for a repaint");
    assert!(count(&page, GREEN) > 4000, "hover must turn the div green");
    assert_eq!(count(&page, RED), 0, "the unhovered colour survived");

    // Off the element entirely: the rule stops matching.
    assert!(page.set_hover_at(300.0, 250.0), "leaving must ask for a repaint");
    assert!(count(&page, RED) > 4000, "leaving must restore the base colour");
}

#[test]
fn hovering_a_child_hovers_its_ancestors() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         #outer { width: 200px; height: 100px; background: #ff0000 }\
         #outer:hover { background: #00ff00 }\
         #inner { width: 50px; height: 50px }\
         </style><div id='outer'><p id='inner'>x</p></div></body></html>",
    );
    assert!(count(&page, RED) > 4000);

    // The pointer is over the paragraph, not the div, but the div is an
    // ancestor of the hovered element and must match too.
    assert!(page.set_hover_at(10.0, 10.0));
    assert!(
        count(&page, GREEN) > 8000,
        "a hovered descendant must hover its ancestor"
    );
}

#[test]
fn an_unchanged_pointer_costs_no_repaint() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         div { width: 100px; height: 100px; background: #ff0000 }\
         div:hover { background: #00ff00 }\
         </style><div></div></body></html>",
    );
    assert!(page.set_hover_at(10.0, 10.0));
    assert!(
        !page.set_hover_at(20.0, 20.0),
        "the same element under the pointer needs no new frame"
    );
    assert!(!page.set_hover_at(30.0, 30.0), "nor a different point on it");
}
