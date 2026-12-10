//! A page asks for a device, the user answers, and the page hears the answer.
//!
//! The answer travels the whole engine path: the page's script calls the API,
//! the engine raises a prompt for the page's origin, the host answers, and the
//! page's own callback runs at the document's next task. A refusal reaches the
//! page as the error its API reports, and nothing it asked for is reached.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_page::permissions::{self, HostPosition, PermissionDecision, PermissionKind};
use swiftforge_page::{InteractivePage, Viewport};

const PAGE: &str = "<html><body><p>hello</p></body></html>";

fn page() -> InteractivePage {
    let mut page = InteractivePage::new(
        PAGE,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://site.test/app".to_string());
    page
}

fn eval(page: &mut InteractivePage, src: &str) -> String {
    page.eval_for_test(src)
}

#[test]
fn a_prompt_the_user_denies_reaches_the_page_as_an_error() {
    let mut page = page();
    let asked: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let asked = asked.clone();
        permissions::set_permission_handler(
            &page,
            Box::new(move |request| {
                asked.borrow_mut().push(request.kind.as_str().to_string());
                Some(PermissionDecision::deny("the user said no"))
            }),
        );
    }

    page.run_script(
        "navigator.geolocation.getCurrentPosition(\
           function (p) { globalThis.__said = 'granted'; },\
           function (e) { globalThis.__said = e.code + ' ' + e.message; });",
    )
    .expect("the page runs");

    assert_eq!(
        asked.borrow().as_slice(),
        ["geolocation"],
        "the user is asked once, for the capability the page named"
    );
    assert_eq!(
        eval(&mut page, "String(globalThis.__said)"),
        "1 the user said no",
        "a refusal reaches the page as the error its API reports"
    );
    assert_eq!(
        eval(&mut page, "String(globalThis.__lat)"),
        "undefined",
        "a refused request must not deliver a position"
    );
}

#[test]
fn a_deferred_answer_reaches_the_page_at_the_next_frame() {
    let mut page = page();
    let pending: Rc<RefCell<Option<u64>>> = Rc::new(RefCell::new(None));
    {
        let pending = pending.clone();
        permissions::set_permission_handler(
            &page,
            Box::new(move |request| {
                // The user has not answered yet: a shell's prompt is open.
                *pending.borrow_mut() = Some(request.id);
                None
            }),
        );
    }

    page.run_script(
        "navigator.geolocation.getCurrentPosition(\
           function (p) { globalThis.__lat = p.coords.latitude; },\
           function (e) { globalThis.__code = e.code; });",
    )
    .expect("the page runs");
    assert_eq!(
        eval(&mut page, "String(globalThis.__lat)"),
        "undefined",
        "an unanswered prompt must not deliver a fix"
    );

    let id = pending.borrow().expect("the page raised a prompt");
    assert!(
        permissions::resolve_permission(
            &page,
            id,
            PermissionDecision::allow_position(HostPosition {
                latitude: 48.85,
                longitude: 2.35,
                accuracy: 30.0,
            })
        ),
        "the request was still waiting"
    );

    // The answer is a task of the document, like a timer: the host's next frame
    // runs it, and the page's callback sees the fix.
    page.render();
    assert_eq!(eval(&mut page, "String(globalThis.__lat)"), "48.85");
    assert_eq!(
        eval(&mut page, "String(globalThis.__code)"),
        "undefined",
        "an allowed request must not report an error"
    );
}

#[test]
fn an_answer_for_a_request_that_is_not_waiting_settles_nothing() {
    let page = page();
    assert!(
        !permissions::resolve_permission(&page, 99, PermissionDecision::allow()),
        "an unknown id must not settle a prompt"
    );
}

#[test]
fn the_origin_answer_is_remembered_so_the_page_is_asked_once() {
    let mut page = page();
    let asked: Rc<RefCell<usize>> = Rc::new(RefCell::new(0));
    {
        let asked = asked.clone();
        permissions::set_permission_handler(
            &page,
            Box::new(move |_request| {
                *asked.borrow_mut() += 1;
                Some(PermissionDecision::allow_position(HostPosition {
                    latitude: 1.0,
                    longitude: 2.0,
                    accuracy: 3.0,
                }))
            }),
        );
    }

    let ask = "navigator.geolocation.getCurrentPosition(function () {}, function () {});";
    page.run_script(ask).expect("the page runs");
    page.run_script(ask).expect("the page runs again");

    assert_eq!(*asked.borrow(), 1, "one prompt, two requests");
    assert_eq!(
        permissions::state_of(&page, PermissionKind::Geolocation),
        "granted"
    );
    assert_eq!(permissions::requested(&page).len(), 1);
}
