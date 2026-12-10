//! A node wrapper belongs to one document.
//!
//! Every page is `docKey` 0, so a wrapper cached by the previous page answered
//! for the new page's same-numbered node. With a large first page and a small
//! second one the old id is past the end of the new arena: reading a property
//! crashed the Speedometer run in suite 19 (`Document::node`, index 240 of
//! 159) after a suite that used many nodes had run in the same process.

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
fn a_node_id_that_is_not_in_the_document_answers_undefined_instead_of_crashing() {
    // The real shape of this was a wrapper left by an earlier page read against
    // a later page's shorter arena, which panicked in `Document::node` and ended
    // the whole Speedometer run at suite 19. A host must not crash on a stale
    // handle: the property is missing, as it is for any node without it.
    let (ctx, mut interp) = setup("<body><p>x</p></body>");
    run(
        &ctx,
        &mut interp,
        "\
var b = document.body;
b.__nodeId = 9999;
var tag = b.tagName;
if (tag !== undefined) {
  throw new Error('a stale node id answered ' + tag);
}
if (document.documentElement.tagName !== 'HTML') {
  throw new Error('the document stopped answering');
}
",
    );
}

#[test]
fn a_second_page_reads_its_own_nodes_not_the_first_pages() {
    // The first page gets enough nodes that its body sits well past the second
    // page's arena length.
    let mut big = String::from("<body>");
    for i in 0..400 {
        big.push_str(&format!("<div class='row'>{i}</div>"));
    }
    big.push_str("</body>");

    let (first, mut first_interp) = setup(&big);
    run(
        &first,
        &mut first_interp,
        "\
// Keep the wrapper alive after the first page is done with it.
globalThis.__kept = document.body;
if (document.body.textContent.indexOf('399') < 0) { throw new Error('bad first page'); }
",
    );

    let (second, mut second_interp) = setup("<body><p>second page</p></body>");
    run(
        &second,
        &mut second_interp,
        "\
var body = document.body;
if (body.textContent !== 'second page') {
  throw new Error('the second page read text ' + body.textContent);
}
if (body.children.length !== 1) {
  throw new Error('the second page body has ' + body.children.length + ' children');
}
",
    );
    // The first page still answers for its own nodes.
    run(
        &first,
        &mut first_interp,
        "if (globalThis.__kept.children.length !== 400) { throw new Error('first page lost its body'); }",
    );
}
