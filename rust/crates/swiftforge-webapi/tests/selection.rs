//! `Range` and `Selection`: text between boundary points, in document order.

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::WebContext;

const HTML: &str = "<div id='a'>Hello <b>world</b>!</div><div id='b'>two</div>";

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parse(html)));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(interp: &mut Interpreter, js: &str) -> String {
    let prog = swiftforge_js::parse(js).unwrap_or_else(|e| panic!("parse error: {e}"));
    interp
        .run(&prog)
        .unwrap_or_else(|e| panic!("runtime error: {e}"))
        .to_string()
}

#[test]
fn a_range_measures_the_text_between_its_points() {
    let (_ctx, mut interp) = setup(HTML);
    // A new range is collapsed at the document's start.
    assert_eq!(
        run(
            &mut interp,
            "var r = document.createRange();\
             [r.collapsed, r.toString(), r.startContainer.nodeName, r.startOffset].join('|')"
        ),
        "true||#document|0"
    );

    // `selectNodeContents` spans an element: its offsets are child indices.
    assert_eq!(
        run(
            &mut interp,
            "r.selectNodeContents(document.getElementById('a'));\
             [r.toString(), r.startContainer.nodeName, r.startOffset, r.endOffset].join('|')"
        ),
        "Hello world!|DIV|0|3"
    );

    // `selectNode` spans one node, between its siblings.
    assert_eq!(
        run(
            &mut interp,
            "r.selectNode(document.getElementById('b').firstChild); r.toString()"
        ),
        "two"
    );

    // Text points are character offsets inside one text node.
    assert_eq!(
        run(
            &mut interp,
            "var t = document.getElementById('a').firstChild;\
             r.setStart(t, 2); r.setEnd(t, 5);\
             [r.toString(), r.collapsed, r.commonAncestorContainer.nodeName].join('|')"
        ),
        "llo|false|#text"
    );

    // A point that crosses the end of the range collapses it there.
    assert_eq!(
        run(&mut interp, "r.setStart(t, 6); [r.toString(), r.collapsed].join('|')"),
        "|true"
    );
}

#[test]
fn selection_collects_a_range_and_collapses() {
    let (_ctx, mut interp) = setup(HTML);
    assert_eq!(
        run(
            &mut interp,
            "var s = window.getSelection();\
             [s.rangeCount, s.isCollapsed, s.toString(), s === document.getSelection()].join('|')"
        ),
        "0|true||true"
    );

    assert_eq!(
        run(
            &mut interp,
            "var r = document.createRange();\
             r.selectNodeContents(document.getElementById('b'));\
             s.addRange(r);\
             [s.rangeCount, s.isCollapsed, s.toString(), s.type].join('|')"
        ),
        "1|false|two|Range"
    );

    // Anchor and focus are the range's two points.
    assert_eq!(
        run(
            &mut interp,
            "[s.anchorNode.id, s.anchorOffset, s.focusOffset].join('|')"
        ),
        "b|0|1"
    );

    // The range read back is a copy of the selection, not the selection itself.
    assert_eq!(
        run(
            &mut interp,
            "var g = s.getRangeAt(0); g.collapse(true);\
             [g.collapsed, s.toString()].join('|')"
        ),
        "true|two"
    );

    assert_eq!(
        run(&mut interp, "s.removeAllRanges(); [s.rangeCount, s.toString()].join('|')"),
        "0|"
    );

    // `selectAllChildren` selects an element's whole content; `empty` clears it.
    assert_eq!(
        run(
            &mut interp,
            "s.selectAllChildren(document.getElementById('a'));\
             var text = s.toString();\
             s.empty();\
             [text, s.rangeCount, s.isCollapsed].join('|')"
        ),
        "Hello world!|0|true"
    );

    // `collapse(node, offset)` puts a caret inside a child.
    assert_eq!(
        run(
            &mut interp,
            "s.collapse(document.getElementById('a'), 1);\
             [s.rangeCount, s.isCollapsed, s.anchorNode.nodeName, s.anchorOffset].join('|')"
        ),
        "1|true|DIV|1"
    );
}

#[test]
fn range_offsets_count_utf16_units_and_clamp_to_characters() {
    let (_ctx, mut interp) = setup("<div id='u'>a😀b</div>");
    assert_eq!(
        run(
            &mut interp,
            "var r = document.createRange();\
             var t = document.getElementById('u').firstChild;\
             r.selectNodeContents(document.getElementById('u'));\
             var all = r.toString();\
             r.setStart(t, 1); r.setEnd(t, 3);\
             [all, r.toString()].join('|')"
        ),
        // The emoji is two UTF-16 units: offsets 1..3 cover it exactly.
        "a😀b|😀"
    );

    // A boundary inside the surrogate pair drops that character rather than
    // yielding half of it.
    assert_eq!(
        run(
            &mut interp,
            "var t = document.getElementById('u').firstChild;\
             r.setStart(t, 2); r.setEnd(t, 4); r.toString()"
        ),
        "b"
    );
}

#[test]
fn a_range_text_matches_slice_over_the_same_utf16_offsets() {
    let (_ctx, mut interp) = setup("<div id='u'>a😀b</div>");
    // Every boundary pair of `a😀b` (units 0..=4) gives the same text through a
    // Range and through `String.prototype.slice`: they share the index space.
    assert_eq!(
        run(
            &mut interp,
            "var t = document.getElementById('u').firstChild;\
             var r = document.createRange();\
             var bad = [];\
             for (var a = 0; a <= 4; a++) {\
                 for (var b = a; b <= 4; b++) {\
                     r.setStart(t, a);\
                     r.setEnd(t, b);\
                     if (r.toString() !== t.data.slice(a, b)) { bad.push(a + '..' + b); }\
                 }\
             }\
             bad.join(',') || 'ok'"
        ),
        "ok"
    );
}

#[test]
fn range_and_selection_reject_bad_arguments() {
    let (_ctx, mut interp) = setup(HTML);
    assert_eq!(
        run(
            &mut interp,
            "var shape = [typeof document.createRange, typeof document.getSelection,\
              typeof window.getSelection].join('|');\
             var no_node = ''; try { document.createRange().setStart(undefined, 0); } catch (e) { no_node = e.name; }\
             var too_far = ''; try { document.createRange().setStart(document.getElementById('a'), 99); } catch (e) { too_far = e.name; }\
             var no_contents = ''; try { document.createRange().selectNodeContents(); } catch (e) { no_contents = e.name; }\
             var no_range = ''; try { window.getSelection().getRangeAt(0); } catch (e) { no_range = e.name; }\
             var no_parent = ''; try { document.createRange().selectNode(document); } catch (e) { no_parent = e.name; }\
             [shape, no_node, too_far, no_contents, no_range, no_parent].join('|')"
        ),
        "function|function|function|TypeError|IndexSizeError|TypeError|IndexSizeError|TypeError"
    );
}

/// A native refusal named after a DOM exception (`IndexSizeError`,
/// `NotFoundError`, `WrongDocumentError`) is still an `Error` object: no global
/// constructor carries that name, so it takes the class's prototype — `instanceof
/// Error` holds, `instanceof TypeError` does not, and the tag is `[object Error]`.
#[test]
fn web_dom_error_names_carry_the_error_class_and_prototype() {
    let (_ctx, mut interp) = setup(HTML);
    assert_eq!(
        run(
            &mut interp,
            "function shape(e) {\
               return [e.name, Object.prototype.toString.call(e),\
                       String(Object.getPrototypeOf(e) === Error.prototype),\
                       String(e instanceof Error),\
                       String(e instanceof TypeError)].join('|');\
             }\
             var seen = [];\
             var t = document.getElementById('a').firstChild;\
             var r = document.createRange();\
             try { r.setStart(t, 99); } catch (e) { seen.push(shape(e)); }\
             var s = document.getSelection();\
             s.addRange(document.createRange());\
             var elsewhere = document.createRange();\
             elsewhere.selectNode(document.getElementById('b'));\
             try { s.removeRange(elsewhere); } catch (e) { seen.push(shape(e)); }\
             s.removeAllRanges();\
             var parsed = new DOMParser().parseFromString('<p>x</p>', 'text/html');\
             var foreign = parsed.createRange();\
             foreign.selectNodeContents(parsed.body);\
             try { s.addRange(foreign); } catch (e) { seen.push(shape(e)); }\
             seen.join(' && ')"
        ),
        "IndexSizeError|[object Error]|true|true|false && NotFoundError|[object Error]|true|true|false && WrongDocumentError|[object Error]|true|true|false"
    );
}
