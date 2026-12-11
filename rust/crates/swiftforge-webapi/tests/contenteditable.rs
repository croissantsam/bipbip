//! `contenteditable`: a typed character lands at the caret, a shift+arrow
//! selects a range that a key replaces or deletes, `getSelection()` reads that
//! range, and an IME composes marked text that replaces itself until it
//! commits. `execCommand("insertText")` goes through the same edit path.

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

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, script: &str) -> String {
    let prog = swiftforge_js::parse(script).unwrap();
    EventLoop::run(interp, ctx, &prog).unwrap().to_string()
}

/// Apply one key through the engine path, with the page's own dispatcher.
fn key(
    ctx: &WebContext,
    interp: &mut Interpreter<'static>,
    root: swiftforge_dom::NodeId,
    name: &str,
) -> bool {
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(interp, ctx, root, event, fields);
    };
    swiftforge_webapi::editing::apply_key(&ctx.state.dom, 0, root, name, &mut dispatch)
}

/// Record every composition and edit event the field fires, with its data and
/// whether the edit happened inside a composition.
fn record_edits(ctx: &WebContext, interp: &mut Interpreter<'static>) {
    run(
        ctx,
        interp,
        "let i = document.getElementById('i'); \
         window.log = ''; \
         ['compositionstart', 'compositionupdate', 'compositionend'].forEach(function(t){ \
             i.addEventListener(t, function(e){ window.log += t + ':' + (e.data || '') + ' '; }); \
         }); \
         ['beforeinput', 'input'].forEach(function(t){ \
             i.addEventListener(t, function(e){ \
                 window.log += t + ':' + (e.data || '') + ':' + e.isComposing + ' '; }); \
         });",
    );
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
fn shift_arrow_selects_a_range_that_typing_replaces() {
    let (ctx, mut interp) = setup("<div id='e' contenteditable>abcdef</div>");
    let (root, text) = host(&ctx, "e");
    // A caret after `ab`; two shift+rights select `cd`.
    swiftforge_webapi::editing::place_caret(0, root, text, 2);
    assert!(key(&ctx, &mut interp, root, "Shift+ArrowRight"));
    assert!(key(&ctx, &mut interp, root, "Shift+ArrowRight"));
    let seen = run(
        &ctx,
        &mut interp,
        "let e = document.getElementById('e'); e.focus(); \
         let s = window.getSelection(); \
         [s.toString(), s.isCollapsed, s.rangeCount, s.type, s.anchorOffset, s.focusOffset].join('|')",
    );
    assert_eq!(
        seen, "cd|false|1|Range|2|4",
        "the document selection follows the engine's range"
    );
    // A typed character replaces the range, and the caret lands after it.
    assert!(key(&ctx, &mut interp, root, "X"));
    let d = ctx.state.dom.borrow();
    assert_eq!(d.text_content(root), "abXef");
    drop(d);
    assert_eq!(
        run(&ctx, &mut interp, "window.getSelection().toString()"),
        "",
        "the selection collapses after the replacement"
    );
}

#[test]
fn backspace_deletes_a_range_across_two_text_nodes() {
    let (ctx, mut interp) = setup("<div id='e' contenteditable>ab<span>cd</span>ef</div>");
    let (root, first) = host(&ctx, "e");
    // Caret after `a`; three shift+rights select `bcd` across the span.
    swiftforge_webapi::editing::place_caret(0, root, first, 1);
    for _ in 0..3 {
        assert!(key(&ctx, &mut interp, root, "Shift+ArrowRight"));
    }
    assert_eq!(
        run(
            &ctx,
            &mut interp,
            "document.getElementById('e').focus(); window.getSelection().toString()"
        ),
        "bcd"
    );
    assert!(key(&ctx, &mut interp, root, "Backspace"));
    let d = ctx.state.dom.borrow();
    assert_eq!(d.text_content(root), "aef", "the whole range goes in one edit");
}

#[test]
fn a_composition_replaces_its_marked_text_and_ends_once() {
    let (ctx, mut interp) = setup("<input id='i' value='ab'>");
    let node = {
        let d = ctx.state.dom.borrow();
        d.get_element_by_id(d.root(), "i").expect("field")
    };
    record_edits(&ctx, &mut interp);
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(&mut interp, &ctx, node, event, fields);
    };
    assert!(swiftforge_webapi::editing::compose(
        &ctx.state.dom,
        0,
        node,
        "k",
        false,
        &mut dispatch
    ));
    assert!(swiftforge_webapi::editing::compose(
        &ctx.state.dom,
        0,
        node,
        "か",
        false,
        &mut dispatch
    ));
    assert!(swiftforge_webapi::editing::compose(
        &ctx.state.dom,
        0,
        node,
        "か",
        true,
        &mut dispatch
    ));
    assert_eq!(
        run(&ctx, &mut interp, "window.log"),
        "compositionstart: compositionupdate:k beforeinput:k:true input:k:true \
compositionupdate:か beforeinput:か:true input:か:true compositionend:か ",
        "each update fires its events, and the commit ends the composition once"
    );
    assert_eq!(
        run(&ctx, &mut interp, "document.getElementById('i').value"),
        "abか",
        "the marked text replaces itself instead of stacking up"
    );
}

#[test]
fn a_composition_writes_into_a_contenteditable_host() {
    let (ctx, mut interp) = setup("<div id='e' contenteditable>ab</div>");
    let (root, text) = host(&ctx, "e");
    swiftforge_webapi::editing::place_caret(0, root, text, 1);
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(&mut interp, &ctx, root, event, fields);
    };
    for (marked, commit) in [("に", false), ("にほ", false), ("にほ", true)] {
        assert!(swiftforge_webapi::editing::compose(
            &ctx.state.dom,
            0,
            root,
            marked,
            commit,
            &mut dispatch
        ));
    }
    let d = ctx.state.dom.borrow();
    assert_eq!(d.text_content(root), "aにほb");
    let (_, focus) = swiftforge_webapi::editing::selection_in(&d, 0, root).expect("selection");
    let at = swiftforge_webapi::editing::absolute(&d, root, focus).expect("offset");
    assert_eq!(at, 3, "the caret sits after the committed text");
}

#[test]
fn an_empty_update_cancels_the_composition_and_removes_its_text() {
    let (ctx, mut interp) = setup("<div id='e' contenteditable>ab</div>");
    let (root, text) = host(&ctx, "e");
    swiftforge_webapi::editing::place_caret(0, root, text, 1);
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(&mut interp, &ctx, root, event, fields);
    };
    assert!(swiftforge_webapi::editing::compose(
        &ctx.state.dom,
        0,
        root,
        "k",
        false,
        &mut dispatch
    ));
    // The method cancels its candidate: the marked text goes, nothing stays.
    assert!(swiftforge_webapi::editing::compose(
        &ctx.state.dom,
        0,
        root,
        "",
        true,
        &mut dispatch
    ));
    let d = ctx.state.dom.borrow();
    assert_eq!(d.text_content(root), "ab", "a cancelled composition leaves no text");
}

#[test]
fn text_without_a_composition_is_one_insert_text_edit() {
    let (ctx, mut interp) = setup("<input id='i' value='ab'>");
    let node = {
        let d = ctx.state.dom.borrow();
        d.get_element_by_id(d.root(), "i").expect("field")
    };
    record_edits(&ctx, &mut interp);
    let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
        EventLoop::dispatch_with(&mut interp, &ctx, node, event, fields);
    };
    // The shell sends plain input as a commit with no marked text before it.
    assert!(swiftforge_webapi::editing::compose(
        &ctx.state.dom,
        0,
        node,
        "X",
        true,
        &mut dispatch
    ));
    assert_eq!(
        run(&ctx, &mut interp, "window.log"),
        "beforeinput:X:false input:X:false ",
        "plain text is one insertText edit, with no composition around it"
    );
    assert_eq!(run(&ctx, &mut interp, "document.getElementById('i').value"), "abX");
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
