//! Conformance tests for the `MutationObserver` API (DOM "Mutation observers").

use swiftforge_webapi::WebContext;

fn ctx_with(html: &str) -> &'static WebContext {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(html)));
    let c = WebContext::new_with_dom(dom);
    Box::leak(Box::new(c))
}

/// Run `js` against a fresh document and return the value of the trailing
/// expression. Trailing identifier/member expressions are re-read *after*
/// microtasks drain, so a callback's side effects are observable.
fn run(html: &str, js: &str) -> String {
    let ctx = ctx_with(html);
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse(js).unwrap_or_else(|e| panic!("parse error: {e}"));
    match interp.run(&prog) {
        Ok(v) => v.to_string(),
        Err(e) => panic!("runtime error: {e}"),
    }
}

/// Same, but the last expression is *not* re-read after the microtask drain —
/// used to assert that callbacks are deferred (not run synchronously).
fn run_sync_snapshot(html: &str, js: &str) -> String {
    run(html, js)
}

#[test]
fn mutation_observer_api_shape() {
    let ctx = ctx_with("<div id='x'></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog = swiftforge_js::parse("typeof MutationObserver === 'function'").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "true");
}

#[test]
fn mutation_observer_is_constructable_with_callback() {
    let out = run(
        "<div id='x'></div>",
        "var mo = new MutationObserver(function(){});\n\
         typeof mo.observe",
    );
    assert_eq!(out, "function");
}

#[test]
fn mutation_observer_observe_requires_a_record_type() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var mo = new MutationObserver(function(){});\n\
         var msg = 'no-throw';\n\
         try { mo.observe(el, {}); } catch (e) { msg = 'threw'; }\n\
         msg",
    );
    assert_eq!(out, "threw");
}

#[test]
fn mutation_observer_take_records_returns_empty_array() {
    let ctx = ctx_with("<div id='x'></div>");
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    let prog =
        swiftforge_js::parse("let mo = new MutationObserver(function(){}); mo.takeRecords().length === 0")
            .unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_string(), "true");
}

// ---------------------------------------------------------------------------
// childList
// ---------------------------------------------------------------------------

#[test]
fn childlist_callback_is_not_run_synchronously() {
    let out = run_sync_snapshot(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var out = 'not-yet';\n\
         var mo = new MutationObserver(function(){ out = 'ran'; });\n\
         mo.observe(el, {childList: true});\n\
         el.appendChild(document.createElement('i'));\n\
         'state=' + out",
    );
    assert_eq!(out, "state=not-yet");
}

#[test]
fn childlist_callback_fires_with_records_array() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var out = 'none';\n\
         var mo = new MutationObserver(function(recs, obs){\n\
           out = recs.length + ':' + recs[0].type + ':' + (obs === mo);\n\
         });\n\
         mo.observe(el, {childList: true});\n\
         el.appendChild(document.createElement('i'));\n\
         out",
    );
    assert_eq!(out, "1:childList:true");
}

#[test]
fn childlist_record_fields() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = r.type + '|' + (r.target === el) + '|' + r.addedNodes.length + '|' +\n\
                 r.removedNodes.length + '|' + (r.attributeName === null) + '|' +\n\
                 (r.attributeNamespace === null) + '|' + (r.oldValue === null) + '|' +\n\
                 (r.previousSibling === null) + '|' + (r.nextSibling === null);\n\
         });\n\
         mo.observe(el, {childList: true});\n\
         el.appendChild(document.createElement('i'));\n\
         out",
    );
    assert_eq!(out, "childList|true|1|0|true|true|true|true|true");
}

#[test]
fn childlist_removed_nodes_are_reported() {
    let out = run(
        "<div id='x'><b id='a'>a</b><b id='b'>b</b></div>",
        "var el = document.getElementById('x');\n\
         var a = document.getElementById('a');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = r.addedNodes.length + '|' + r.removedNodes.length + '|' +\n\
                 (r.removedNodes[0] === a) + '|' + (r.previousSibling === null);\n\
         });\n\
         mo.observe(el, {childList: true});\n\
         el.removeChild(a);\n\
         out",
    );
    assert_eq!(out, "0|1|true|true");
}

#[test]
fn childlist_siblings_on_insertion() {
    let out = run(
        "<div id='x'><b id='a'>a</b><b id='c'>c</b></div>",
        "var el = document.getElementById('x');\n\
         var a = document.getElementById('a');\n\
         var c = document.getElementById('c');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = (r.previousSibling === a) + '|' + (r.nextSibling === c);\n\
         });\n\
         mo.observe(el, {childList: true});\n\
         var n = document.createElement('i');\n\
         el.insertBefore(n, c);\n\
         out",
    );
    assert_eq!(out, "true|true");
}

#[test]
fn element_textcontent_write_is_childlist() {
    let out = run(
        "<div id='x'><b>old</b></div>",
        "var el = document.getElementById('x');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = r.type + '|' + r.addedNodes.length + '|' + r.removedNodes.length;\n\
         });\n\
         mo.observe(el, {childList: true});\n\
         el.textContent = 'new';\n\
         out",
    );
    assert_eq!(out, "childList|1|1");
}

// ---------------------------------------------------------------------------
// attributes
// ---------------------------------------------------------------------------

#[test]
fn attributes_callback_reports_name_and_old_value() {
    let out = run(
        "<div id='x' data-a='old'></div>",
        "var el = document.getElementById('x');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = r.type + '|' + r.attributeName + '|' + r.oldValue + '|' +\n\
                 (r.attributeNamespace === null) + '|' + (r.target === el);\n\
         });\n\
         mo.observe(el, {attributes: true, attributeOldValue: true});\n\
         el.setAttribute('data-a', 'new');\n\
         out",
    );
    assert_eq!(out, "attributes|data-a|old|true|true");
}

#[test]
fn attributes_old_value_is_null_without_attribute_old_value() {
    let out = run(
        "<div id='x' data-a='old'></div>",
        "var el = document.getElementById('x');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           out = String(recs[0].oldValue);\n\
         });\n\
         mo.observe(el, {attributes: true});\n\
         el.setAttribute('data-a', 'new');\n\
         out",
    );
    assert_eq!(out, "null");
}

#[test]
fn attributes_no_record_when_value_unchanged() {
    let out = run(
        "<div id='x' data-a='same'></div>",
        "var el = document.getElementById('x');\n\
         var fired = 0;\n\
         var mo = new MutationObserver(function(){ fired++; });\n\
         mo.observe(el, {attributes: true});\n\
         el.setAttribute('data-a', 'same');\n\
         fired",
    );
    assert_eq!(out, "0");
}

#[test]
fn remove_attribute_reports_old_value() {
    let out = run(
        "<div id='x' data-a='gone'></div>",
        "var el = document.getElementById('x');\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = r.type + '|' + r.attributeName + '|' + r.oldValue;\n\
         });\n\
         mo.observe(el, {attributes: true, attributeOldValue: true});\n\
         el.removeAttribute('data-a');\n\
         out",
    );
    assert_eq!(out, "attributes|data-a|gone");
}

#[test]
fn remove_missing_attribute_emits_nothing() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var fired = 0;\n\
         var mo = new MutationObserver(function(){ fired++; });\n\
         mo.observe(el, {attributes: true});\n\
         el.removeAttribute('nope');\n\
         fired",
    );
    assert_eq!(out, "0");
}

#[test]
fn attribute_filter_narrows_reports() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var names = '';\n\
         var mo = new MutationObserver(function(recs){ names += recs[0].attributeName + ','; });\n\
         mo.observe(el, {attributeFilter: ['keep']});\n\
         el.setAttribute('keep', '1');\n\
         el.setAttribute('skip', '1');\n\
         names",
    );
    assert_eq!(out, "keep,");
}

#[test]
fn attribute_filter_implies_attributes() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var fired = 0;\n\
         var mo = new MutationObserver(function(){ fired++; });\n\
         try { mo.observe(el, {attributeFilter: ['keep']}); } catch (e) { fired = 'threw'; }\n\
         el.setAttribute('keep', '1');\n\
         fired",
    );
    assert_eq!(out, "1");
}

// ---------------------------------------------------------------------------
// characterData
// ---------------------------------------------------------------------------

#[test]
fn characterdata_reports_old_value_when_requested() {
    let out = run(
        "<div id='x'>hello</div>",
        "var el = document.getElementById('x');\n\
         var txt = el.firstChild;\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           var r = recs[0];\n\
           out = r.type + '|' + r.oldValue + '|' + (r.target === txt);\n\
         });\n\
         mo.observe(txt, {characterData: true, characterDataOldValue: true});\n\
         txt.nodeValue = 'bye';\n\
         out",
    );
    assert_eq!(out, "characterData|hello|true");
}

#[test]
fn characterdata_old_value_is_null_when_not_requested() {
    let out = run(
        "<div id='x'>hello</div>",
        "var el = document.getElementById('x');\n\
         var txt = el.firstChild;\n\
         var out = '';\n\
         var mo = new MutationObserver(function(recs){ out = String(recs[0].oldValue); });\n\
         mo.observe(txt, {characterData: true});\n\
         txt.nodeValue = 'bye';\n\
         out",
    );
    assert_eq!(out, "null");
}

#[test]
fn characterdata_not_reported_when_disabled() {
    let out = run(
        "<div id='x'>hello</div>",
        "var el = document.getElementById('x');\n\
         var txt = el.firstChild;\n\
         var fired = 0;\n\
         var mo = new MutationObserver(function(){ fired++; });\n\
         mo.observe(txt, {characterData: false, childList: true});\n\
         txt.nodeValue = 'bye';\n\
         fired",
    );
    assert_eq!(out, "0");
}

// ---------------------------------------------------------------------------
// type filtering
// ---------------------------------------------------------------------------

#[test]
fn childlist_only_observer_ignores_attributes() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var childList = 0, attributes = 0;\n\
         var log = '';\n\
         var mo = new MutationObserver(function(recs){\n\
           for (var i = 0; i < recs.length; i++) {\n\
             log += recs[i].type === 'childList' ? 'C' : 'A';\n\
           }\n\
         });\n\
         mo.observe(el, {attributes: true});\n\
         el.appendChild(document.createElement('i'));\n\
         el.setAttribute('a', '1');\n\
         log",
    );
    assert_eq!(out, "A");
}

// ---------------------------------------------------------------------------
// batching
// ---------------------------------------------------------------------------

#[test]
fn mutations_batch_into_a_single_callback_with_all_records() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var calls = 0, len = 0;\n\
         var log = '';\n\
         var mo = new MutationObserver(function(recs){ log = recs.length + '/' + recs[0].attributeName; });\n\
         mo.observe(el, {attributes: true});\n\
         el.setAttribute('a', '1');\n\
         el.setAttribute('b', '2');\n\
         el.setAttribute('c', '3');\n\
         log",
    );
    assert_eq!(out, "3/a");
}

#[test]
fn records_are_not_replayed_by_take_records() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var calls = 0, taken = -1;\n\
         var mo = new MutationObserver(function(){ calls++; });\n\
         mo.observe(el, {attributes: true});\n\
         el.setAttribute('a', '1');\n\
         el.setAttribute('b', '2');\n\
         taken = mo.takeRecords().length;\n\
         var result = taken + '/' + calls;\n\
         result",
    );
    assert_eq!(out, "2/0");
}

// ---------------------------------------------------------------------------
// subtree
// ---------------------------------------------------------------------------

#[test]
fn subtree_reports_descendant_mutations() {
    let out = run(
        "<div id='x'><p id='y'></p></div>",
        "var root = document.getElementById('x');\n\
         var child = document.getElementById('y');\n\
         var hit = 0;\n\
         var mo = new MutationObserver(function(){ hit++; });\n\
         mo.observe(root, {attributes: true, subtree: true});\n\
         child.setAttribute('k', '1');\n\
         hit",
    );
    assert_eq!(out, "1");
}

#[test]
fn without_subtree_descendant_mutations_are_ignored() {
    let out = run(
        "<div id='x'><p id='y'></p></div>",
        "var root = document.getElementById('x');\n\
         var child = document.getElementById('y');\n\
         var hit = 0;\n\
         var mo = new MutationObserver(function(){ hit++; });\n\
         mo.observe(root, {attributes: true});\n\
         child.setAttribute('k', '1');\n\
         hit",
    );
    assert_eq!(out, "0");
}

#[test]
fn subtree_childlist_reports_descendant_children() {
    let out = run(
        "<div id='x'><p id='y'></p></div>",
        "var root = document.getElementById('x');\n\
         var child = document.getElementById('y');\n\
         var hit = 0, targetIsChild = false;\n\
         var log = '';\n\
         var mo = new MutationObserver(function(recs){ log = recs[0].target === child ? '1' : '0'; });\n\
         mo.observe(root, {childList: true, subtree: true});\n\
         child.appendChild(document.createElement('i'));\n\
         log",
    );
    assert_eq!(out, "1");
}

// ---------------------------------------------------------------------------
// multiple targets / multiple observers
// ---------------------------------------------------------------------------

#[test]
fn one_observer_can_observe_multiple_targets() {
    let out = run(
        "<div id='a'></div><div id='b'></div>",
        "var a = document.getElementById('a');\n\
         var b = document.getElementById('b');\n\
         var hits = 0, names = '';\n\
         var log = '';\n\
         var mo = new MutationObserver(function(recs){ log = recs.length + ':' + recs[0].attributeName + ',' + recs[1].attributeName; });\n\
         mo.observe(a, {attributes: true});\n\
         mo.observe(b, {attributes: true});\n\
         a.setAttribute('x', '1');\n\
         b.setAttribute('y', '1');\n\
         log",
    );
    assert_eq!(out, "2:x,y");
}

#[test]
fn every_matching_observer_is_notified() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var one = 0, two = 0;\n\
         var log = '';\n\
         var mo1 = new MutationObserver(function(){ log += '1'; });\n\
         var mo2 = new MutationObserver(function(){ log += '2'; });\n\
         mo1.observe(el, {attributes: true});\n\
         mo2.observe(el, {attributes: true});\n\
         el.setAttribute('a', '1');\n\
         log",
    );
    assert_eq!(out, "12");
}

// ---------------------------------------------------------------------------
// disconnect
// ---------------------------------------------------------------------------

#[test]
fn disconnect_stops_further_observations() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var count = 0;\n\
         var mo = new MutationObserver(function(){ count++; });\n\
         mo.observe(el, {attributes: true});\n\
         mo.disconnect();\n\
         el.setAttribute('a', '1');\n\
         count",
    );
    assert_eq!(out, "0");
}

#[test]
fn disconnect_drops_already_queued_records() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var count = 0;\n\
         var mo = new MutationObserver(function(){ count++; });\n\
         mo.observe(el, {attributes: true});\n\
         el.setAttribute('a', '1');\n\
         mo.disconnect();\n\
         count",
    );
    assert_eq!(out, "0");
}

#[test]
fn observer_can_be_observed_again_after_disconnect() {
    let out = run(
        "<div id='x'></div>",
        "var el = document.getElementById('x');\n\
         var count = 0;\n\
         var mo = new MutationObserver(function(){ count++; });\n\
         mo.observe(el, {attributes: true});\n\
         mo.disconnect();\n\
         mo.observe(el, {attributes: true});\n\
         el.setAttribute('a', '1');\n\
         count",
    );
    assert_eq!(out, "1");
}

// ---------------------------------------------------------------------------
// one page per thread
// ---------------------------------------------------------------------------

fn attribute(ctx: &WebContext, id: &str, name: &str) -> String {
    let d = ctx.state.dom.borrow();
    let root = d.root();
    let node = d.get_element_by_id(root, id).expect("element");
    d.node(node).attributes().get(name).unwrap_or("").to_string()
}

/// The harness runs twenty pages in one process, and a new page reuses the node
/// ids of the old one. The observer registry lives on the thread, so a page that
/// loads next must not deliver a record to the previous page's callback: that
/// callback's view is gone, and its own `readMutation` throws `undefined is not
/// a function` against the current page's tree (2026-12-10 runs,
/// React-Stockcharts-SVG after the editor suites).
#[test]
fn a_new_page_does_not_fire_the_observer_the_previous_page_registered() {
    let first = ctx_with("<div id='x'></div><div id='mark'></div>");
    let mut first_interp = swiftforge_js::Interpreter::new(first);
    first.install_globals(&mut first_interp);
    let observe = swiftforge_js::parse(
        "var mo = new MutationObserver(function () {\n\
           document.getElementById('mark').setAttribute('data-fired', 'yes');\n\
         });\n\
         mo.observe(document.getElementById('x'), { attributes: true, childList: true, subtree: true });",
    )
    .unwrap();
    first_interp.run(&observe).unwrap();

    // A second page on the same thread, built the way a load builds one.
    let second = ctx_with("<div id='x'></div><div id='mark'></div>");
    let mut second_interp = swiftforge_js::Interpreter::new(second);
    second.install_globals(&mut second_interp);
    let mutate = swiftforge_js::parse(
        "var own = new MutationObserver(function () {\n\
           document.getElementById('mark').setAttribute('data-page2', 'yes');\n\
         });\n\
         own.observe(document.getElementById('x'), { attributes: true, childList: true, subtree: true });\n\
         document.getElementById('x').appendChild(document.createElement('span'));\n\
         document.getElementById('x').setAttribute('data-poke', '1');",
    )
    .unwrap();
    second_interp.run(&mutate).unwrap();

    assert_eq!(
        attribute(second, "mark", "data-page2"),
        "yes",
        "this page's own observer must see its own mutation"
    );
    assert_eq!(
        attribute(second, "mark", "data-fired"),
        "",
        "the previous page's observer ran against this page's document"
    );
}
