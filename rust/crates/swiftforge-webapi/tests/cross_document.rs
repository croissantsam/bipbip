//! Cross-document node adoption.
//!
//! `NodeId`s are arena indices, so they are only meaningful inside the
//! document that allocated them. Moving a node from another document (e.g.
//! `document.importNode` results, `DOMParser` output, iframe documents) must
//! copy the subtree instead of splicing the foreign id into the target arena.

use swiftforge_webapi::WebContext;

fn ctx_with(html: &str) -> &'static WebContext {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(html)));
    let c = WebContext::new_with_dom(dom);
    Box::leak(Box::new(c))
}

/// Run `js` and return the value of the trailing expression.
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

#[test]
fn replace_children_adopts_nodes_from_another_document() {
    let out = run(
        "<ul class='todo-list'></ul>",
        "var ul = document.querySelector('.todo-list');\n\
         var parsed = new DOMParser().parseFromString('<li class=\"todo\">a</li><li class=\"todo\">b</li>', 'text/html');\n\
         ul.replaceChildren(...parsed.body.childNodes);\n\
         ul.children.length + '|' + ul.firstChild.className + '|' + parsed.body.children.length",
    );
    assert_eq!(out, "2|todo|0");
}

#[test]
fn append_adopts_a_foreign_node() {
    let out = run(
        "<div id='a'></div>",
        "var host = document.getElementById('a');\n\
         var parsed = new DOMParser().parseFromString('<span class=\"x\">hi</span>', 'text/html');\n\
         host.append(parsed.body.firstChild);\n\
         host.children.length + '|' + host.firstChild.className + '|' + host.textContent",
    );
    assert_eq!(out, "1|x|hi");
}

#[test]
fn append_child_adopts_a_foreign_node() {
    let out = run(
        "<div id='a'></div>",
        "var host = document.getElementById('a');\n\
         var parsed = new DOMParser().parseFromString('<b class=\"y\">ok</b>', 'text/html');\n\
         host.appendChild(parsed.body.firstChild);\n\
         host.children.length + '|' + host.firstChild.tagName + '|' + host.textContent",
    );
    assert_eq!(out, "1|B|ok");
}

#[test]
fn prepend_adopts_a_foreign_node() {
    let out = run(
        "<div id='a'><i>tail</i></div>",
        "var host = document.getElementById('a');\n\
         var parsed = new DOMParser().parseFromString('<b>head</b>', 'text/html');\n\
         host.prepend(parsed.body.firstChild);\n\
         host.children.length + '|' + host.firstChild.tagName + '|' + host.textContent",
    );
    assert_eq!(out, "2|B|headtail");
}

#[test]
fn append_child_of_the_same_document_keeps_identity() {
    let out = run(
        "<div id='a'><span id='s'>x</span></div><div id='b'></div>",
        "var s = document.getElementById('s');\n\
         var b = document.getElementById('b');\n\
         b.appendChild(s);\n\
         b.children.length + '|' + (b.firstChild === s) + '|' + document.getElementById('a').children.length",
    );
    assert_eq!(out, "1|true|0");
}

#[test]
fn string_arguments_still_become_text_nodes() {
    let out = run(
        "<div id='a'></div>",
        "var host = document.getElementById('a');\n\
         host.append('plain ', 42);\n\
         host.children.length + '|' + host.textContent",
    );
    assert_eq!(out, "0|plain 42");
}
