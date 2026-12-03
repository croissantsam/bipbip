//! Keyboard: a key reaches the element the last click focused.
//!
//! There is no key event queue and no OS focus yet — the shell hands one key at
//! a time to `InteractivePage::key`, and the page decides whether a text control
//! takes it. That is the part these tests pin down.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://site.test/".to_string());
    page
}

fn value(page: &mut InteractivePage, id: &str) -> String {
    page.run_script(&format!("document.getElementById('{id}').value"))
        .expect("value")
        .to_string()
}

const FORM: &str = "<html><body style='margin:0'>\
     <input id='i' style='width:120px;height:24px'>\
     <div style='width:120px;height:60px;background-color:#00ff00'></div>\
     </body></html>";

#[test]
fn typing_edits_the_focused_input() {
    let mut page = page(FORM);
    page.render();
    // A click on the control focuses it, so keys go there.
    page.click_at(10.0, 10.0);
    assert!(page.key("h"), "the input did not take the key");
    assert!(page.key("i"));
    assert!(page.key("Backspace"));
    assert!(page.key("!"));
    assert_eq!(value(&mut page, "i"), "h!");
}

#[test]
fn a_click_off_the_control_takes_the_keyboard_back() {
    let mut page = page(FORM);
    page.render();
    page.click_at(10.0, 10.0);
    assert!(page.key("a"));
    // The div is not focusable: the next key is nobody's.
    page.click_at(10.0, 40.0);
    assert!(!page.key("b"), "a key with no focused control was consumed");
    assert_eq!(value(&mut page, "i"), "a");
}

#[test]
fn a_key_event_carries_its_key_and_edits_precede_input() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <input id='i' style='width:120px;height:24px'>\
         <script>\
           var i = document.getElementById('i');\
           function note(s) {\
             var b = document.body;\
             b.setAttribute('data-seen', (b.getAttribute('data-seen') || '') + s);\
           }\
           i.addEventListener('keydown', function(e){ note('down:' + e.key + ' '); });\
           i.addEventListener('input', function(e){ note('input:' + i.value); });\
         </script></body></html>",
    );
    page.run_inline_scripts();
    page.render();
    page.click_at(10.0, 10.0);
    assert!(page.key("x"));
    let seen = page
        .run_script("document.body.getAttribute('data-seen')")
        .expect("seen")
        .to_string();
    assert_eq!(
        seen, "down:x input:x",
        "keydown must carry the key, and input must follow the edit"
    );
}

#[test]
fn a_named_key_edits_nothing_but_is_still_the_control_s_own() {
    let mut page = page(FORM);
    page.render();
    page.click_at(10.0, 10.0);
    assert!(page.key("a"));
    // Arrows and modifiers reach the control but change no text.
    assert!(page.key("ArrowLeft"));
    assert!(page.key("Shift"));
    assert_eq!(value(&mut page, "i"), "a");
    // Enter fires `change`.
    assert!(page.key("Enter"));
}
