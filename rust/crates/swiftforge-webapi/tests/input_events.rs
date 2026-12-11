//! An edit fires `beforeinput` before the DOM changes and `input` after it, so
//! a handler reads the old value in the first and the new one in the second.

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

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, script: &str) {
    let prog = swiftforge_js::parse(script).unwrap();
    EventLoop::run(interp, ctx, &prog).unwrap();
}

/// Register a listener that records what the field held at each event.
fn record(ctx: &WebContext, interp: &mut Interpreter<'static>) {
    run(
        ctx,
        interp,
        "let i = document.getElementById('i'); \
         window.log = ''; \
         i.addEventListener('beforeinput', function(e){ \
             window.log += 'before:' + i.value + ':' + e.inputType + ' '; }); \
         i.addEventListener('input', function(e){ \
             window.log += 'input:' + i.value + ':' + e.inputType + ' '; });",
    );
}

fn edit(ctx: &WebContext, interp: &mut Interpreter<'static>, key: &str) -> String {
    let node = {
        let d = ctx.state.dom.borrow();
        d.get_element_by_id(d.root(), "i").expect("field")
    };
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(interp, ctx, node, event, fields);
    };
    assert!(
        swiftforge_webapi::editing::apply_key(&ctx.state.dom, 0, node, key, &mut dispatch),
        "the field must take {key}"
    );
    let prog = swiftforge_js::parse("window.log").unwrap();
    EventLoop::run(interp, ctx, &prog).unwrap().to_string()
}

#[test]
fn an_edit_fires_beforeinput_then_input() {
    let (ctx, mut interp) = setup("<input id='i' value='ab'>");
    record(&ctx, &mut interp);
    assert_eq!(
        edit(&ctx, &mut interp, "X"),
        "before:ab:insertText input:abX:insertText ",
        "beforeinput sees the old value and input the new one, in that order"
    );
}

#[test]
fn backspace_fires_beforeinput_then_input_and_deletes_before_the_caret() {
    let (ctx, mut interp) = setup("<input id='i' value='ab'>");
    record(&ctx, &mut interp);
    assert_eq!(
        edit(&ctx, &mut interp, "Backspace"),
        "before:ab:deleteContentBackward input:a:deleteContentBackward ",
        "a delete reports its own input type and edits before the caret"
    );
}
