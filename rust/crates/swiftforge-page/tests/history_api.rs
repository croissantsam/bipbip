//! `history.pushState`/`replaceState`: a client-side router moves the document
//! URL without a load — and then reads it back through `location` — while the
//! page can never navigate itself onto another origin.

use swiftforge_page::{InteractivePage, Viewport};

fn page() -> InteractivePage {
    let mut page = InteractivePage::new(
        "<p>x</p>",
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://a.example/app/page.html".to_string());
    page
}

fn eval(page: &mut InteractivePage, src: &str) -> String {
    match page.run_script(src) {
        Ok(value) => value.to_string(),
        Err(error) => format!("error: {error}"),
    }
}

#[test]
fn push_state_moves_the_document_url_without_loading() {
    let mut page = page();
    eval(&mut page, "history.pushState({n: 1}, '', '/app/other')");
    assert_eq!(eval(&mut page, "location.pathname"), "/app/other");
    assert_eq!(eval(&mut page, "location.href"), "https://a.example/app/other");
    assert_eq!(eval(&mut page, "history.length"), "2");
    assert_eq!(eval(&mut page, "history.state.n"), "1");
}

#[test]
fn replace_state_rewrites_the_entry_instead_of_adding_one() {
    let mut page = page();
    eval(&mut page, "history.pushState({n: 1}, '', '/app/one')");
    eval(&mut page, "history.replaceState({n: 2}, '', '/app/two')");
    assert_eq!(eval(&mut page, "location.pathname"), "/app/two");
    assert_eq!(eval(&mut page, "history.length"), "2", "replace must not grow history");
    assert_eq!(eval(&mut page, "history.state.n"), "2");
}

#[test]
fn a_relative_url_resolves_against_the_current_document() {
    let mut page = page();
    eval(&mut page, "history.pushState({}, '', 'sibling')");
    assert_eq!(eval(&mut page, "location.pathname"), "/app/sibling");
    eval(&mut page, "history.pushState({}, '', '../up')");
    assert_eq!(eval(&mut page, "location.pathname"), "/up");
}

#[test]
fn another_origin_is_refused_and_the_url_survives() {
    let mut page = page();
    let error = eval(&mut page, "history.pushState({}, '', 'https://evil.example/x')");
    assert!(
        error.contains("SecurityError"),
        "a cross-origin push must be refused, got {error:?}"
    );
    assert_eq!(
        eval(&mut page, "location.href"),
        "https://a.example/app/page.html",
        "a refused push must not move the document"
    );
    assert_eq!(eval(&mut page, "history.length"), "1");
}

#[test]
fn the_state_object_is_carried_and_starts_null() {
    let mut page = page();
    assert_eq!(eval(&mut page, "history.state"), "null");
    eval(&mut page, "history.pushState({user: 'sam', steps: [1, 2]}, '', '/app/x')");
    assert_eq!(eval(&mut page, "history.state.user"), "sam");
    assert_eq!(eval(&mut page, "history.state.steps.length"), "2");
    // A later entry replaces the state it carries, as a router expects.
    eval(&mut page, "history.replaceState(null, '', '/app/y')");
    assert_eq!(eval(&mut page, "history.state"), "null");
}
