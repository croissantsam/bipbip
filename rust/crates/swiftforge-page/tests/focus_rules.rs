//! `:focus` follows the element a click focused, and `:focus-within` follows its
//! ancestors. The engine sets the chain from its own focus state on every
//! render, so this is the whole path: click → focus → cascade → paint.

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
fn a_clicked_control_matches_focus() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         button { width: 100px; height: 100px; background: #ff0000; border: 0 }\
         button:focus { background: #00ff00 }\
         </style><button>x</button></body></html>",
    );
    assert!(count(&page, RED) > 4000, "the button starts red");

    page.click_at(10.0, 10.0);
    page.render();
    assert!(
        count(&page, GREEN) > 4000,
        "a clicked button must match :focus"
    );
    assert_eq!(count(&page, RED), 0, "the unfocused colour survived");
}

#[test]
fn focus_within_matches_an_ancestor_of_the_focused_control() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         #wrap { width: 200px; height: 100px; background: #ff0000 }\
         #wrap:focus-within { background: #00ff00 }\
         #field { width: 80px; height: 20px }\
         </style><div id='wrap'><input id='field'></div></body></html>",
    );
    assert!(count(&page, RED) > 4000);

    page.click_at(10.0, 10.0);
    page.render();
    assert!(
        count(&page, GREEN) > 4000,
        "focusing a descendant must match its ancestor's :focus-within"
    );
}

#[test]
fn a_click_off_the_control_clears_focus() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         button { width: 100px; height: 100px; background: #ff0000; border: 0 }\
         button:focus { background: #00ff00 }\
         </style><button>x</button></body></html>",
    );
    page.click_at(10.0, 10.0);
    page.render();
    assert!(count(&page, GREEN) > 4000);

    // A click on the body focuses nothing, as in a browser.
    page.click_at(300.0, 250.0);
    page.render();
    assert!(
        count(&page, RED) > 4000,
        "clicking away must drop the focus ring's rule"
    );
}
