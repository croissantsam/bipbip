//! `Element.removeAttributeNode` and `setAttributeNode`.
//!
//! CodeMirror's line synchroniser empties a reused line node with
//! `while (node.attributes.length) node.removeAttributeNode(node.attributes[0])`
//! and then rewrites `class`; both calls were absent, so the editor threw
//! inside `clearAttributes` on the second render.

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
fn remove_attribute_node_empties_the_attribute_map_one_node_at_a_time() {
    let (ctx, mut interp) = setup("<div id='d' class='a' title='t'></div>");
    run(
        &ctx,
        &mut interp,
        "\
var d = document.getElementById('d');
var names = [];
while (d.attributes.length) {
  var gone = d.removeAttributeNode(d.attributes[0]);
  names.push(gone.name);
}
if (names.join(',') !== 'id,class,title') {
  throw new Error('removed ' + names.join(','));
}
if (d.attributes.length !== 0 || d.hasAttribute('class')) {
  throw new Error('an attribute survived: ' + d.outerHTML);
}
d.className = 'b';
if (d.className !== 'b') {
  throw new Error('the element cannot take a class again: ' + d.outerHTML);
}
",
    );
}

#[test]
fn set_attribute_node_answers_the_attr_it_replaced() {
    let (ctx, mut interp) = setup("<div id='d' class='old'></div>");
    run(
        &ctx,
        &mut interp,
        "\
var d = document.getElementById('d');
var replacement = { name: 'class', value: 'new' };
var previous = d.setAttributeNode(replacement);
if (!previous || previous.value !== 'old') {
  throw new Error('setAttributeNode answered ' + previous);
}
if (d.className !== 'new') {
  throw new Error('the attribute did not change: ' + d.outerHTML);
}
",
    );
}

#[test]
fn removing_an_attribute_the_element_does_not_have_is_an_error() {
    let (ctx, mut interp) = setup("<div id='d'></div>");
    run(
        &ctx,
        &mut interp,
        "\
var d = document.getElementById('d');
var threw = false;
try { d.removeAttributeNode({ name: 'nope', value: '' }); } catch (e) { threw = true; }
if (!threw) {
  throw new Error('removing a missing attribute did not throw');
}
",
    );
}
