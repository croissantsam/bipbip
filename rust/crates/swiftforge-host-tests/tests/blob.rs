//! `Blob`: the bytes a recorder hands the page, and the readers that take them
//! back out.
//!
//! A page that records a stream needs somewhere to keep the output. A blob is
//! that place: it copies what a caller put in, and `text()`, `arrayBuffer()` and
//! `slice()` give the bytes back unchanged.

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
fn a_blob_keeps_its_parts_and_reads_them_back() {
    // A string part and a byte part make one blob; its size and type are the
    // caller's, and both readers give the same bytes back.
    let (ctx, mut interp) = setup("<body></body>");
    run(
        &ctx,
        &mut interp,
        "\
var blob = new Blob(['ab', new Uint8Array([99, 100])], { type: 'Text/Plain' });
if (blob.size !== 4) { throw new Error('size ' + blob.size); }
if (blob.type !== 'text/plain') { throw new Error('type ' + blob.type); }
var part = blob.slice(2, 4);
if (part.size !== 2) { throw new Error('slice size ' + part.size); }
if (part.type !== '') { throw new Error('slice type ' + part.type); }
blob.text().then(function (text) {
  if (text !== 'abcd') { throw new Error('text ' + text); }
  return blob.arrayBuffer();
}).then(function (buffer) {
  if (buffer.byteLength !== 4) { throw new Error('length ' + buffer.byteLength); }
  var view = new Uint8Array(buffer);
  if (view[0] !== 97 || view[2] !== 99) {
    throw new Error('bytes ' + view[0] + ',' + view[2]);
  }
  return part.text();
}).then(function (text) {
  if (text !== 'cd') { throw new Error('slice text ' + text); }
  document.title = 'ok';
});
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}

#[test]
fn a_part_that_is_not_bytes_is_a_type_error() {
    // Nothing is guessed: a number part is refused by name.
    let (ctx, mut interp) = setup("<body></body>");
    run(
        &ctx,
        &mut interp,
        "\
var name = 'none';
try {
  new Blob([42]);
} catch (e) {
  name = e.name;
}
document.title = name;
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "TypeError");
}
