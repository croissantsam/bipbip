//! `customElements` and the element constructors, installed by
//! `WebContext::install_globals`. Split out of `context/install.rs` to keep
//! every file under the size limit (`AGENTS.md` rule 6). The code is the same;
//! only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::{event_ctor, WebContext};

impl WebContext {
    /// `customElements.define`: a definition the interpreter marks, so an
    /// upgraded element runs its constructor.
    pub(crate) fn install_custom_elements(&self, global: &swiftforge_js::runtime::Env) {
        let cer = Value::object();
        let st_ce = self.state.clone();
        if let Value::Object(o) = &cer {
            o.borrow_mut().set(
                "define",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, a| {
                    let name = a.first().map(|v| v.to_string()).unwrap_or_default();
                    let ctor = a.get(1).cloned().unwrap_or(Value::Undefined);
                    it.mark_custom_element(&ctor, &name);
                    st_ce.custom_elements.borrow_mut().insert(name, ctor);
                    Ok(Value::Undefined)
                })))),
            );
            o.borrow_mut().set(
                "get",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                })))),
            );
        }
        global
            .borrow_mut()
            .define("customElements".to_string(), cer);
    }

    /// The element constructors a bundle checks with `instanceof` before it
    /// touches a node.
    pub(crate) fn install_element_ctors(&self, global: &swiftforge_js::runtime::Env) {
        for name in [
            "HTMLElement",
            "HTMLUnknownElement",
            "ShadowRoot",
            "DocumentFragment",
            "HTMLTemplateElement",
            "CSSStyleDeclaration",
            "SVGElement",
            "Document",
            "HTMLDivElement",
            "HTMLInputElement",
            "HTMLAnchorElement",
            "HTMLButtonElement",
            "HTMLUListElement",
            "HTMLLIElement",
            "HTMLSpanElement",
            "HTMLStyleElement",
        ] {
            global
                .borrow_mut()
                .define(name.to_string(), event_ctor(name));
        }
    }
}
