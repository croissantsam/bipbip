//! Forms: a click on a submit button, or Enter in a field, asks the embedder to
//! load the form's target — the same request `location.assign` makes.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://site.test/find.html".to_string());
    page
}

// The field and the button sit on their own lines so a hit test can reach each.
const SEARCH: &str = "<html><body style='margin:0'>\
     <form action='/search'>\
       <div style='width:200px;height:24px'>\
         <input name='q' style='width:120px;height:24px'></div>\
       <div style='width:200px;height:24px'>\
         <input type='submit' style='width:60px;height:24px'></div>\
     </form></body></html>";

#[test]
fn clicking_a_submit_button_sends_its_form() {
    let mut page = page(SEARCH);
    page.render();
    // The button is on the second line; the field sends its (empty) value too.
    page.click_at(10.0, 40.0);
    assert_eq!(
        page.take_navigation().map(|n| n.url).as_deref(),
        Some("https://site.test/search?q="),
        "the click must submit the form"
    );
}

#[test]
fn enter_in_a_field_submits_its_form() {
    let mut page = page(SEARCH);
    page.render();
    page.click_at(10.0, 10.0);
    assert!(page.key("h"));
    assert!(page.key("i"));
    assert!(page.key("Enter"));
    assert_eq!(
        page.take_navigation().map(|n| n.url).as_deref(),
        Some("https://site.test/search?q=hi"),
        "Enter must submit the form with what the field holds"
    );
}

#[test]
fn a_form_without_action_goes_back_to_its_own_url() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <form><input name='page' value='2'>\
         <button style='width:60px;height:24px'>Go</button></form></body></html>",
    );
    page.render();
    // A `<button>` with no type is a submit button.
    page.click_at(10.0, 40.0);
    assert_eq!(
        page.take_navigation().map(|n| n.url).as_deref(),
        Some("https://site.test/find.html?page=2")
    );
}

#[test]
fn a_pressed_submit_button_sends_its_own_name_and_value() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <form action='/x'><div style='width:200px;height:24px'>\
           <input type='submit' name='go' value='send' style='width:100px;height:24px'>\
         </div></form></body></html>",
    );
    page.render();
    page.click_at(10.0, 10.0);
    assert_eq!(
        page.take_navigation().map(|n| n.url).as_deref(),
        Some("https://site.test/x?go=send"),
        "the button the user pressed is part of the submission"
    );
}
