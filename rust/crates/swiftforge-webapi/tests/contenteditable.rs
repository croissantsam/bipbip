//! `contenteditable`: a typed character lands at the caret, and
//! `execCommand("insertText")` does the same through the same edit path.
//!
//! The model is the page's own: no IME, no composition, and no range selection
//! inside the host (a caret only). Those absences are written in
//! `docs/standards/parity.md`, not hidden here.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let dom = Rc::new(RefCell::new(swiftforge_html::parse(html)));
    let ctx = Box::leak(Box::new(WebContext::new_with_dom(dom)));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn host(ctx: &WebContext, id: &str) -> (swiftforge_dom::NodeId, swiftforge_dom::NodeId) {
    let d = ctx.state.dom.borrow();
    let root = d.get_element_by_id(d.root(), id).expect("element");
    let text = d.node(root).children()[0];
    (root, text)
}

#[test]
fn typing_into_a_contenteditable_inserts_a_character_at_the_caret() {
    let (ctx, mut interp) = setup("<div id='e' contenteditable>abcdef</div>");
    let (root, text) = host(&ctx, "e");
    // A caret in the middle of the text, which is what a click places.
    swiftforge_webapi::editing::place_caret(0, root, text, 3);
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(&mut interp, &ctx, root, event, fields);
    };
    assert!(
        swiftforge_webapi::editing::apply_key(&ctx.state.dom, 0, root, "X", &mut dispatch),
        "the editable host must take a printable key"
    );
    let d = ctx.state.dom.borrow();
    assert_eq!(
        d.text_content(root),
        "abcXdef",
        "the character goes at the caret, not at the end"
    );
}

#[test]
fn exec_insert_text_inserts_at_the_caret() {
    let (ctx, mut interp) = setup("<div id='e' contenteditable>ab</div>");
    let (root, text) = host(&ctx, "e");
    swiftforge_webapi::editing::place_caret(0, root, text, 1);
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(&mut interp, &ctx, root, event, fields);
    };
    assert!(swiftforge_webapi::editing::exec_command(
        &ctx.state.dom,
        0,
        root,
        "insertText",
        "-",
        &mut dispatch
    ));
    let d = ctx.state.dom.borrow();
    assert_eq!(d.text_content(root), "a-b");
}

#[test]
fn contenteditable_is_inherited_and_a_false_child_stops_it() {
    let (ctx, mut interp) = setup(
        "<div id='e' contenteditable><span id='i'></span>\
         <span id='o' contenteditable='false'></span></div>",
    );
    let prog = swiftforge_js::parse(
        "let i = document.getElementById('i'); \
         let o = document.getElementById('o'); \
         let e = document.getElementById('e'); \
         i.isContentEditable + '|' + o.isContentEditable + '|' + e.contentEditable",
    )
    .unwrap();
    let value = EventLoop::run(&mut interp, &ctx, &prog).unwrap();
    assert_eq!(
        value.to_string(),
        "true|false|true",
        "the attribute is inherited, and a false child stops it"
    );
}
