//! Groups of page globals installed by `WebContext::install_globals`, split
//! out of `context/install.rs` to keep every file under the 1000-line limit
//! (`AGENTS.md` rule 6). The code is the same; only where it lives changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_jquery(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env) {
        // jQuery: minimal stub so jQuery/Backbone bundles load. Full jQuery is
        // not implemented; this provides a callable `jQuery`/`$` that returns a
        // chainable object and runs `$(fn)` ready-callbacks synchronously.
        let chain_fn: Value =
            Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| Ok(this)))));
        let jq_proto = Value::object();
        let jq_methods = [
            "each",
            "ready",
            "on",
            "off",
            "one",
            "trigger",
            "bind",
            "unbind",
            "delegate",
            "undelegate",
            "live",
            "die",
            "hover",
            "toggle",
            "click",
            "focus",
            "blur",
            "change",
            "submit",
            "keydown",
            "keyup",
            "keypress",
            "mousedown",
            "mouseup",
            "mousemove",
            "mouseenter",
            "mouseleave",
            "mouseover",
            "mouseout",
            "load",
            "unload",
            "resize",
            "scroll",
            "error",
            "ajax",
            "get",
            "post",
            "getJSON",
            "getScript",
            "when",
            "deferred",
            "Callbacks",
            "extend",
            "noConflict",
            "holdReady",
            "release",
            "contains",
            "unique",
            "merge",
            "grep",
            "map",
            "inArray",
            "isArray",
            "isFunction",
            "isEmptyObject",
            "isPlainObject",
            "type",
            "now",
            "trim",
            "param",
            "parseJSON",
            "parseXML",
            "parseHTML",
            "makeArray",
            "globalEval",
            "css",
            "attr",
            "prop",
            "val",
            "text",
            "html",
            "find",
            "children",
            "parent",
            "append",
            "prepend",
            "remove",
            "empty",
            "show",
            "hide",
            "fadeIn",
            "fadeOut",
            "slideDown",
            "slideUp",
            "animate",
            "addClass",
            "removeClass",
            "toggleClass",
            "hasClass",
            "eq",
            "first",
            "last",
            "next",
            "prev",
            "siblings",
            "closest",
            "filter",
            "not",
            "is",
            "has",
            "slice",
            "toArray",
            "get",
            "pushStack",
            "end",
            "add",
            "addBack",
            "contents",
            "wrap",
            "wrapAll",
            "wrapInner",
            "unwrap",
            "replaceWith",
            "replaceAll",
            "detach",
            "before",
            "after",
            "insertBefore",
            "insertAfter",
            "appendTo",
            "prependTo",
            "clone",
            "removeAttr",
            "removeProp",
            "width",
            "height",
            "innerWidth",
            "innerHeight",
            "outerWidth",
            "outerHeight",
            "offset",
            "position",
            "scrollTop",
            "scrollLeft",
            "offsetParent",
            "parents",
            "parentsUntil",
            "nextAll",
            "prevAll",
            "nextUntil",
            "prevUntil",
            "contents",
            "index",
            "size",
            "length",
        ];
        let o = jq_proto.as_object();
        let mut b = o.borrow_mut();
        for m in jq_methods.iter() {
            b.set(*m, chain_fn.clone());
        }
        b.set("fn", jq_proto.clone());
        b.set("prototype", jq_proto.clone());
        b.set("jquery", Value::string("3.6.0"));
        drop(b);
        let jq_proto_c = jq_proto.clone();
        let jquery_fn = Value::Function(Rc::new(Function::Native(Box::new(move |i, _t, args| {
            if let Some(Value::Function(f)) = args.first() {
                let _ = i.invoke(Value::Undefined, Value::Function(f.clone()), Vec::new());
            }
            Ok(jq_proto_c.clone())
        }))));
        // Bundles feature-detect through the *function*: `jQuery.fn.jquery`,
        // `jQuery.extend`, `jQuery.ajax`. Function statics live in the
        // interpreter's function-property table, so mirror them there rather
        // than on the collection object only.
        for m in jq_methods.iter() {
            let _ = interp.set_function_property(&jquery_fn, m, chain_fn.clone());
        }
        let _ = interp.set_function_property(&jquery_fn, "fn", jq_proto.clone());
        let _ = interp.set_function_property(&jquery_fn, "prototype", jq_proto.clone());
        let _ = interp.set_function_property(&jquery_fn, "jquery", Value::string("3.6.0"));
        global
            .borrow_mut()
            .define("jQuery".to_string(), jquery_fn.clone());
        global
            .borrow_mut()
            .define("$".to_string(), jquery_fn.clone());
        let window_val = global.borrow().get("window");
        if let Some(Value::Object(wo)) = window_val {
            let mut wb = wo.borrow_mut();
            wb.set("jQuery", jquery_fn.clone());
            wb.set("$", jquery_fn.clone());
        }
    }
}
