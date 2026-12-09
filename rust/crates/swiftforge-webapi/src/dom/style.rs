use super::*;

/// Read the node's `style` attribute as ordered `(name, value)` pairs.
pub(crate) fn read_style_props(dom: &SharedDom, node: NodeId) -> Vec<(String, String)> {
    let text = dom
        .borrow()
        .node(node)
        .attributes()
        .get("style")
        .unwrap_or("")
        .to_string();
    text.split(';')
        .filter_map(|part| {
            let (k, v) = part.split_once(':')?;
            let k = k.trim();
            if k.is_empty() {
                None
            } else {
                Some((k.to_string(), v.trim().to_string()))
            }
        })
        .collect()
}

pub(crate) fn write_style_props(dom: &SharedDom, node: NodeId, props: &[(String, String)]) {
    let text = props
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(";");
    let mut d = dom.borrow_mut();
    if text.is_empty() {
        d.node_mut(node).attributes_mut().remove("style");
    } else {
        d.node_mut(node).attributes_mut().set("style".into(), text);
    }
}

pub(crate) fn set_inline_style(dom: &SharedDom, node: NodeId, name: &str, value: &str) {
    if name.is_empty() {
        return;
    }
    let mut props = read_style_props(dom, node);
    if let Some(pos) = props.iter().position(|(k, _)| k.eq_ignore_ascii_case(name)) {
        if value.is_empty() {
            props.remove(pos);
        } else {
            props[pos].1 = value.to_string();
        }
    } else if !value.is_empty() {
        props.push((name.to_string(), value.to_string()));
    }
    write_style_props(dom, node, &props);
}

pub(crate) fn remove_inline_style(dom: &SharedDom, node: NodeId, name: &str) -> String {
    let mut props = read_style_props(dom, node);
    let old = props
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    props.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    write_style_props(dom, node, &props);
    old
}

/// Map an IDL style property name (`backgroundColor`) to its CSS name
/// (`background-color`), preserving custom properties verbatim.
pub(crate) fn css_property_name(key: &str) -> String {
    if key.starts_with("--") || key == "cssText" {
        return key.to_string();
    }
    if key == "cssFloat" {
        return "float".to_string();
    }
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if c.is_ascii_uppercase() {
            let vendor = i == 0
                && (key.starts_with("Webkit") || key.starts_with("Moz") || key.starts_with("ms"));
            if vendor {
                out.push('-');
            } else if !out.ends_with('-') {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn style_value(dom: &SharedDom, _doc_key: usize, node: NodeId) -> Value {
    let obj = Value::Object(Rc::new(RefCell::new(Object::new("CSSStyleDeclaration"))));
    let d = dom.clone();
    set_method(&obj, "setProperty", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        let value = args.get(1).map(|v| v.to_string()).unwrap_or_default();
        set_inline_style(&d, node, &name, &value);
        Ok(Value::Undefined)
    });
    let d = dom.clone();
    set_method(&obj, "removeProperty", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        Ok(Value::string(remove_inline_style(&d, node, &name)))
    });
    let d = dom.clone();
    set_method(&obj, "getPropertyValue", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        let props = read_style_props(&d, node);
        Ok(props
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&name))
            .map(|(_, v)| Value::string(v.clone()))
            .unwrap_or_else(|| Value::string("")))
    });
    // Reflect property assignment (`el.style.width = "10px"`, used by React)
    // into the real style attribute so the cascade sees it.
    let d = dom.clone();
    obj.as_object()
        .borrow_mut()
        .set_assign_hook(Rc::new(move |key, v| {
            let value = v.to_string();
            if key == "cssText" {
                let mut props = Vec::new();
                for part in value.split(';') {
                    if let Some((k, val)) = part.split_once(':') {
                        if !k.trim().is_empty() {
                            props.push((k.trim().to_string(), val.trim().to_string()));
                        }
                    }
                }
                write_style_props(&d, node, &props);
                return;
            }
            let name = css_property_name(key);
            set_inline_style(&d, node, &name, &value);
        }));
    obj
}

pub(crate) fn class_list_value(dom: &SharedDom, doc_key: usize, node: NodeId) -> Value {
    let obj = Value::Object(Rc::new(RefCell::new(Object::new("DOMTokenList"))));
    let _ = (dom, doc_key);
    let dom2 = dom.clone();
    set_method(&obj, "add", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let mut d = dom2.borrow_mut();
        let existing = d
            .node(node)
            .attributes()
            .get("class")
            .unwrap_or("")
            .to_string();
        let mut classes: Vec<String> = existing
            .split_ascii_whitespace()
            .map(|s| s.to_string())
            .collect();
        if !classes.contains(&class) {
            classes.push(class);
        }
        d.node_mut(node)
            .attributes_mut()
            .set("class".into(), classes.join(" "));
        Ok(Value::Undefined)
    });
    let dom2 = dom.clone();
    set_method(&obj, "remove", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let mut d = dom2.borrow_mut();
        let existing = d
            .node(node)
            .attributes()
            .get("class")
            .unwrap_or("")
            .to_string();
        let classes: Vec<String> = existing
            .split_ascii_whitespace()
            .filter(|c| *c != class)
            .map(|s| s.to_string())
            .collect();
        d.node_mut(node)
            .attributes_mut()
            .set("class".into(), classes.join(" "));
        Ok(Value::Undefined)
    });
    let dom2 = dom.clone();
    set_method(&obj, "contains", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let d = dom2.borrow();
        let has = d
            .node(node)
            .attributes()
            .classes()
            .contains(&class.as_str());
        Ok(Value::Bool(has))
    });
    let dom2 = dom.clone();
    set_method(&obj, "toggle", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let force = args.get(1).map(|v| v.is_truthy());
        let mut d = dom2.borrow_mut();
        let existing = d
            .node(node)
            .attributes()
            .get("class")
            .unwrap_or("")
            .to_string();
        let mut classes: Vec<String> = existing
            .split_ascii_whitespace()
            .map(|s| s.to_string())
            .collect();
        let has = classes.contains(&class);
        let result = match force {
            Some(true) => {
                if !has {
                    classes.push(class);
                }
                true
            }
            Some(false) => {
                classes.retain(|c| c != &class);
                false
            }
            None => {
                if has {
                    classes.retain(|c| c != &class);
                    false
                } else {
                    classes.push(class);
                    true
                }
            }
        };
        d.node_mut(node)
            .attributes_mut()
            .set("class".into(), classes.join(" "));
        Ok(Value::Bool(result))
    });
    obj
}

/// The style a page reads through `getComputedStyle`.
///
/// The engine runs no cascade or layout of its own: the host's painted boxes
/// are the one source of geometry (see `observers.rs`). A node with a painted
/// box answers that box's size; anything else answers the viewport, which is
/// what a block element with no explicit width fills. Padding is not modelled
/// and answers `0px`, so `fitWidth`'s `width - padding` stays the box width.
pub(crate) fn computed_style(state: &crate::context::WebState, element: &Value) -> Value {
    let node = crate::dom::unwrap_node(element);
    let doc_key = crate::dom::unwrap_doc_key(element);
    let (w, h) = {
        let layout = state.layout.borrow();
        let from_box = node.and_then(|n| layout.as_ref().and_then(|s| s.box_size(doc_key, n)));
        let fallback = state.viewport.get();
        let viewport = layout.as_ref().map(|s| s.viewport).unwrap_or(fallback);
        from_box.unwrap_or(viewport)
    };
    let values: Vec<(&'static str, String)> = vec![
        ("width", format!("{}px", w)),
        ("height", format!("{}px", h)),
        ("padding-left", "0px".to_string()),
        ("padding-right", "0px".to_string()),
        ("padding-top", "0px".to_string()),
        ("padding-bottom", "0px".to_string()),
    ];
    let obj = Value::Object(Rc::new(RefCell::new(Object::new("CSSStyleDeclaration"))));
    if let Value::Object(o) = &obj {
        let mut b = o.borrow_mut();
        for (k, v) in &values {
            b.set(*k, Value::string(v.clone()));
        }
        b.set("paddingLeft", Value::string("0px"));
        b.set("paddingRight", Value::string("0px"));
        b.set("paddingTop", Value::string("0px"));
        b.set("paddingBottom", Value::string("0px"));
    }
    let lookup = values;
    set_method(&obj, "getPropertyValue", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        let name = css_property_name(&name);
        Ok(lookup
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| Value::string(v.clone()))
            .unwrap_or_else(|| Value::string("")))
    });
    set_method(&obj, "setProperty", move |_i, _t, _a| Ok(Value::Undefined));
    set_method(&obj, "removeProperty", move |_i, _t, _a| Ok(Value::string("")));
    obj
}
