//! A screen reader is told what the page contains: role, name, frame.
//!
//! The tree comes from the live document and from layout geometry, so a hidden
//! box is not in it and an exposed frame is where the box was painted.

use swiftforge_page::a11y::{AccessibilityTree, Live, Role};
use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 600.0,
            height: 400.0,
        },
    );
    page.set_page_url("https://a11y.test/".to_string());
    page.render();
    page
}

#[test]
fn a_button_exposes_its_role_its_name_and_its_frame() {
    let page = page(
        "<html><body style='margin:0'>\
         <button id='save' style='margin:10px;width:120px;height:40px;border:0;padding:0'>\
           Save draft\
         </button>\
         <button id='gone' style='display:none'>Delete everything</button>\
         </body></html>",
    );

    let tree = AccessibilityTree::of(&page);
    let buttons: Vec<_> = tree.all().into_iter().filter(|n| n.role == Role::Button).collect();
    assert_eq!(
        buttons.len(),
        1,
        "a display:none button must not be exposed: {:?}",
        buttons.iter().map(|b| &b.name).collect::<Vec<_>>()
    );

    let button = buttons[0];
    assert_eq!(button.name, "Save draft", "the button's text is its name");
    assert_eq!(button.role.name(), "button");
    assert!(
        button.exact_frame,
        "a button has its own box, so its frame is exact"
    );
    assert_eq!(
        (button.frame.x, button.frame.y),
        (10.0, 10.0),
        "the frame is the laid-out border box, in document coordinates"
    );
    assert_eq!(
        (button.frame.width, button.frame.height),
        (120.0, 40.0),
        "the frame is the size layout gave the button"
    );
}

#[test]
fn the_tree_serializes_the_roles_the_names_and_the_frames() {
    // The shell builds its NSAccessibility elements from this string, so the
    // shape is pinned here: a missing or unescaped field is a silent hole for a
    // screen reader.
    let page = page(
        "<html><body style='margin:0'>\
         <button id='save' aria-label='Save &quot;go&quot;' \
           style='margin:10px;width:120px;height:40px;border:0;padding:0'>Save draft</button>\
         </body></html>",
    );

    let json = AccessibilityTree::of(&page).to_json();
    assert!(
        json.contains("\"role\":\"document\""),
        "the root is the document: {json}"
    );
    assert!(
        json.contains("\"role\":\"button\""),
        "the button's role is its name to the shell: {json}"
    );
    assert!(
        json.contains("\"name\":\"Save \\\"go\\\"\""),
        "a quote in the name is escaped, not left to break the JSON: {json}"
    );
    assert!(
        json.contains("\"frame\":{\"x\":10,\"y\":10,\"width\":120,\"height\":40}"),
        "the frame is the laid-out box: {json}"
    );
    assert!(
        json.contains("\"exactFrame\":true"),
        "a node with its own box says its frame is exact: {json}"
    );
    assert!(
        json.contains("\"children\":[") && json.ends_with("]}"),
        "children are nested and the object closes: {json}"
    );
}

#[test]
fn a_live_region_announces_its_change() {
    let mut page = page(
        "<html><body style='margin:0'>\
         <p id='status' aria-live='polite' role='status'>Ready</p>\
         <p id='menu'>File Edit View</p>\
         </body></html>",
    );

    let before = AccessibilityTree::of(&page);
    let regions = before.live_regions();
    assert_eq!(regions.len(), 1, "only the live region is spoken");
    assert_eq!(regions[0].text, "Ready");
    assert_eq!(regions[0].live, Live::Polite);
    assert!(
        before.announcements_since(&before).is_empty(),
        "nothing changed, so nothing is announced"
    );

    page.run_script("document.getElementById('status').textContent = 'Saved 3 files'")
        .expect("script");
    page.render();

    let after = AccessibilityTree::of(&page);
    let spoken = after.announcements_since(&before);
    assert_eq!(
        spoken.len(),
        1,
        "exactly the changed live region is announced, not the menu beside it: {spoken:?}"
    );
    assert_eq!(spoken[0].text, "Saved 3 files");
    assert_eq!(spoken[0].politeness, Live::Polite);
    assert!(
        !spoken[0].text.contains("Edit"),
        "the menu text is not part of the announcement"
    );
}
