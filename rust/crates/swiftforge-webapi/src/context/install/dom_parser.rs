//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the 1000-line
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;
use crate::context::events::find_tag;
use crate::dom::wrap_node_keyed;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_dom_parser(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env) {
        // DOMParser
        let dstate = self.state.clone();
        global.borrow_mut().define(
            "DOMParser".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let parser = Value::object();
                let st = dstate.clone();
                parser.as_object().borrow_mut().set(
                    "parseFromString",
                    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                        let html = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let doc = Rc::new(RefCell::new(swiftforge_html::parse(&html)));
                        // register in shared registry under a fresh docKey
                        let key = {
                            let mut docs = st.documents.borrow_mut();
                            docs.push(doc.clone());
                            docs.len() - 1
                        };
                        doc.borrow_mut().set_doc_key(key);
                        let root = doc.borrow().root();
                        let dv = wrap_node_keyed(&doc, key, root);
                        dv.as_object()
                            .borrow_mut()
                            .set("readyState", Value::string("complete"));
                        dv.as_object()
                            .borrow_mut()
                            .set("__isDomParserDoc", Value::Bool(true));
                        if let Some(b) = find_tag(&doc.borrow(), "body") {
                            dv.as_object()
                                .borrow_mut()
                                .set("body", wrap_node_keyed(&doc, key, b));
                        }
                        Ok(dv)
                    })))),
                );
                Ok(parser)
            })))),
        );

    }
}
