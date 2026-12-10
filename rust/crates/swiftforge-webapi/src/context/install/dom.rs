//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the 1000-line
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;
use crate::context::events::event_ctor;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_dom_globals(&self, interp: &mut Interpreter, global: &swiftforge_js::runtime::Env) {
        // Common DOM constructor globals.
        // Node constructor with constants - returns `this` to work with `super()` calls
        let node_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            // Return the `this` value (a[0] is not used; the interpreter passes `this` separately)
            // For constructor calls, the interpreter should pass the new instance as `this`
            // We return the `this` value which is the first element of args in some runtimes,
            // but here we need to return the receiver. The interpreter's `invoke` passes `this` as the first arg.
            // Actually, the native function signature is (interp, this, args). The `this` is the receiver.
            // We can't access `this` directly here, but the interpreter returns `this` if the function returns undefined.
            // Let's return undefined to let the interpreter use the receiver.
            Ok(Value::Undefined)
        }))));
        if let Value::Object(o) = &node_ctor {
            o.borrow_mut().set("ELEMENT_NODE", Value::Number(1.0));
            o.borrow_mut().set("ATTRIBUTE_NODE", Value::Number(2.0));
            o.borrow_mut().set("TEXT_NODE", Value::Number(3.0));
            o.borrow_mut().set("CDATA_SECTION_NODE", Value::Number(4.0));
            o.borrow_mut()
                .set("ENTITY_REFERENCE_NODE", Value::Number(5.0));
            o.borrow_mut().set("ENTITY_NODE", Value::Number(6.0));
            o.borrow_mut()
                .set("PROCESSING_INSTRUCTION_NODE", Value::Number(7.0));
            o.borrow_mut().set("COMMENT_NODE", Value::Number(8.0));
            o.borrow_mut().set("DOCUMENT_NODE", Value::Number(9.0));
            o.borrow_mut()
                .set("DOCUMENT_TYPE_NODE", Value::Number(10.0));
            o.borrow_mut()
                .set("DOCUMENT_FRAGMENT_NODE", Value::Number(11.0));
            o.borrow_mut().set("NOTATION_NODE", Value::Number(12.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_DISCONNECTED", Value::Number(1.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_PRECEDING", Value::Number(2.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_FOLLOWING", Value::Number(4.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_CONTAINS", Value::Number(8.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_CONTAINED_BY", Value::Number(16.0));
            o.borrow_mut().set(
                "DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC",
                Value::Number(32.0),
            );
        }
        global.borrow_mut().define("Node".to_string(), node_ctor);

        // Element, HTMLElement - return `this` for `super()` calls
        for name in ["Element", "HTMLElement"] {
            let ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            }))));
            global.borrow_mut().define(name.to_string(), ctor);
        }
        // `Element.prototype.attachShadow` must be a function: pages gate a
        // Shadow DOM app on `!!Element.prototype.attachShadow`, and the native
        // method is served per node, so the constructor's prototype has none.
        // The shim delegates to the node's own method, which the interpreter
        // resolves before it consults the prototype.
        if let Ok(prog) = swiftforge_js::parse(
            "Element.prototype.attachShadow=function(i){return this.attachShadow(i)};\
             HTMLElement.prototype.attachShadow=Element.prototype.attachShadow;\
             Node.prototype.__domNodeInterface=1;\
             Element.prototype.__domElementInterface=1;\
             HTMLElement.prototype.__domElementInterface=1;",
        ) {
            let _ = interp.run(&prog);
        }

        for name in [
            "NodeList",
            "HTMLCollection",
            "EventTarget",
            "Event",
            "CustomEvent",
            "KeyboardEvent",
            "MouseEvent",
            "WheelEvent",
            "FocusEvent",
            "InputEvent",
            // Feature detection reads `typeof PromiseRejectionEvent`: a page
            // that cannot report an unhandled rejection is taken for an old
            // engine, and core-js then replaces the native Promise.
            "PromiseRejectionEvent",
        ] {
            global
                .borrow_mut()
                .define(name.to_string(), event_ctor(name));
        }
        global
            .borrow_mut()
            .define("CustomEvent".to_string(), event_ctor("CustomEvent"));

    }
}
