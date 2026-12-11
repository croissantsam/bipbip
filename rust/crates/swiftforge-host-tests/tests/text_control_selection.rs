//! A text control's own selection: `selectionStart`, `selectionEnd`,
//! `selectionDirection` and `setSelectionRange` over the value's UTF-16
//! offsets. It is the control's selection, not the document's `Selection`.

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

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, script: &str) -> String {
    let prog = swiftforge_js::parse(script).unwrap();
    EventLoop::run(interp, ctx, &prog).unwrap().to_string()
}

#[test]
fn set_selection_range_selects_the_given_characters() {
    let (ctx, mut interp) = setup("<input id='i' value='hello'>");
    let seen = run(
        &ctx,
        &mut interp,
        "let i = document.getElementById('i'); \
         i.setSelectionRange(2, 5); \
         let first = i.selectionStart + ',' + i.selectionEnd + ',' + i.selectionDirection \
             + ',' + i.value.substring(i.selectionStart, i.selectionEnd); \
         i.setSelectionRange(0, 99); \
         let clamped = i.selectionStart + ',' + i.selectionEnd; \
         i.selectionStart = 4; \
         i.selectionEnd = 1; \
         first + '|' + clamped + '|' + i.selectionStart + ',' + i.selectionEnd",
    );
    assert_eq!(
        seen, "2,5,none,llo|0,5|1,1",
        "three characters are selected, an offset past the end clamps, and a backwards end collapses the range"
    );
}

#[test]
fn a_textarea_value_is_its_text_and_its_selection_defaults_to_the_end() {
    let (ctx, mut interp) = setup("<textarea id='t'>two words</textarea>");
    let seen = run(
        &ctx,
        &mut interp,
        "let t = document.getElementById('t'); \
         t.value + '|' + t.selectionStart + '|' + t.selectionEnd",
    );
    assert_eq!(seen, "two words|9|9");
}
