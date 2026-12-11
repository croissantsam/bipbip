//! `document.hasFocus()` and `document.activeElement`.
//!
//! CodeMirror reads both before it starts its input observers: it calls
//! `ownerDocument.hasFocus()` and compares `root.activeElement` with its own
//! content element. Neither member existed, so the call was `undefined` and the
//! editor threw from `InputState` — an engine gap, not the editor's.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse(html);
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

#[test]
fn document_has_focus_is_a_method_and_answers_that_the_page_holds_it() {
    let (ctx, mut interp) = setup("<body><p>text</p></body>");
    run(
        &ctx,
        &mut interp,
        "\
if (typeof document.hasFocus !== 'function') {
  throw new Error('document.hasFocus is ' + typeof document.hasFocus);
}
if (document.hasFocus() !== true) {
  throw new Error('the page does not hold focus: ' + document.hasFocus());
}
",
    );
}

#[test]
fn active_element_is_the_body_until_a_control_takes_focus() {
    let (ctx, mut interp) = setup("<body><input id='a'><input id='b'></body>");
    run(
        &ctx,
        &mut interp,
        "\
var a = document.getElementById('a');
var b = document.getElementById('b');
if (document.activeElement !== document.body) {
  throw new Error('activeElement starts as ' + document.activeElement);
}
a.focus();
if (document.activeElement !== a) {
  throw new Error('activeElement after a.focus() is ' + document.activeElement);
}
b.focus();
if (document.activeElement !== b) {
  throw new Error('a second focus() did not move the active element');
}
b.blur();
if (document.activeElement !== document.body) {
  throw new Error('activeElement after blur is ' + document.activeElement);
}
if (document.hasFocus() !== true) {
  throw new Error('blurring an element took focus away from the page');
}
",
    );
}

#[test]
fn a_document_that_is_not_the_page_does_not_hold_focus() {
    let (ctx, mut interp) = setup("<body><p>text</p></body>");
    run(
        &ctx,
        &mut interp,
        "\
var other = document.implementation.createHTMLDocument('t');
if (other.hasFocus() !== false) {
  throw new Error('a second document claims focus: ' + other.hasFocus());
}
if (other.hasFocus() !== false) {
  throw new Error('the page lost focus to a document it made');
}
if (document.hasFocus() !== true) {
  throw new Error('the page no longer holds focus');
}
",
    );
}
