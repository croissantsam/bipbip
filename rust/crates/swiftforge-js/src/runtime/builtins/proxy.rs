use super::*;

impl<'a> Interpreter<'a> {
    /// `new Proxy(target, handler)`: a wrapper object carrying the pair, built
    /// by `Object::become_proxy`. The trap routing lives in `runtime/proxy.rs`.
    pub(crate) fn install_proxy(&mut self) {
        self.global.borrow_mut().define(
            "Proxy".to_string(),
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let target = a.first().cloned().unwrap_or(Value::Undefined);
                let handler = a.get(1).cloned().unwrap_or(Value::Undefined);
                if !matches!(target, Value::Object(_) | Value::Function(_)) {
                    return Err(Error::new("TypeError: Proxy target must be an object"));
                }
                if !matches!(handler, Value::Object(_)) {
                    return Err(Error::new("TypeError: Proxy handler must be an object"));
                }
                let proxy = Value::object();
                if let Value::Object(p) = &proxy {
                    p.borrow_mut().become_proxy(target, handler);
                }
                Ok(proxy)
            })))),
        );
    }
}
