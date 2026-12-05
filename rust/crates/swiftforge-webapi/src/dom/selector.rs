use super::*;

/// Match all element descendants against a selector string, within `scope`.
pub fn query_all(d: &Document, scope: NodeId, selector: &str) -> Vec<NodeId> {
    let sel = match swiftforge_css::parse_selector(selector.trim()) {
        Some(s) => s,
        None => return Vec::new(),
    };
    d.descendants(scope)
        .into_iter()
        .filter(|&id| swiftforge_css::matches_selector(d, &sel, id))
        .collect()
}

/// A minimal `FontFaceSet` (`document.fonts`): `load()` returns a resolved
/// Promise (no web fonts are actually fetched yet), `check()` is always true.
pub(crate) fn fonts_value() -> Value {
    let fonts = Value::object();
    fonts.as_object().borrow_mut().set(
        "load",
        Value::Function(Rc::new(Function::Native(Box::new(|it, _t, _a| {
            let p = it.new_promise();
            it.resolve_promise(p.clone(), Value::array(Vec::new()))?;
            Ok(Value::Promise(p))
        })))),
    );
    fonts.as_object().borrow_mut().set(
        "check",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Bool(true))
        })))),
    );
    fonts.as_object().borrow_mut().set(
        "add",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );
    fonts.as_object().borrow_mut().set(
        "delete",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Bool(false))
        })))),
    );
    fonts.as_object().borrow_mut().set(
        "clear",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );
    fonts
}
