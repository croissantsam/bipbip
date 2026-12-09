//! `Proxy`: the target/handler pair and the hooks that run the traps.
//!
//! A proxy is a plain object carrying its `(target, handler)` pair in
//! `Object::proxy`. Keeping it on the object means an ordinary member access
//! pays one `None` check (no table lookup, no allocation), and no host crate
//! that builds objects has to know about proxies.
//!
//! Every operation that can be trapped is routed here by its one primitive:
//! `get_member`, `set_member`, `property_in` (`in`), `delete_property`,
//! `own_keys`, `call_with_this` (`apply`) and `construct`. With no trap the
//! operation forwards to the target, as the spec requires.
use super::*;
use crate::value::has_in;

/// The `(target, handler)` pair when `o` is a proxy.
pub(crate) fn proxy_of(o: &Value) -> Option<(Value, Value)> {
    match o {
        Value::Object(o) => o.borrow().proxy.clone(),
        _ => None,
    }
}

impl<'a> Interpreter<'a> {
    /// `handler[name]` when it is a function. `None` means the trap is absent,
    /// and the caller forwards the operation to the target.
    pub(crate) fn proxy_trap(&mut self, handler: &Value, name: &str) -> Result<Option<Value>> {
        let trap = self.get_member(handler, name)?;
        Ok(match trap {
            Value::Function(_) => Some(trap),
            _ => None,
        })
    }

    /// `key in target`, with the `has` trap.
    pub(crate) fn property_in(&mut self, target: &Value, key: &str) -> Result<bool> {
        if let Some((t, handler)) = proxy_of(target) {
            if let Some(trap) = self.proxy_trap(&handler, "has")? {
                return Ok(self
                    .invoke(Value::Undefined, trap, vec![t, Value::string(key)])?
                    .is_truthy());
            }
            return self.property_in(&t, key);
        }
        if has_in(target, key) {
            return Ok(true);
        }
        // `has_in` walked everything the object stores. Only an object without a
        // prototype of its own still has a link it never saw — the one its class
        // carries — so only that case continues here, along the same chain a
        // member lookup walks.
        if let Value::Object(o) = target {
            if o.borrow().proto.is_none() {
                let mut cur = self.chain_start(o);
                while let Some(Value::Object(p)) = cur {
                    let (own, accessor) = {
                        let b = p.borrow();
                        (b.has_own(key), b.get_accessor(key).is_some())
                    };
                    if own || accessor {
                        return Ok(true);
                    }
                    cur = self.chain_start(&p);
                }
            }
        }
        if self.ctx.has_prop(target, key) {
            return Ok(true);
        }
        Ok(false)
    }

    /// `[[GetOwnProperty]](key) !== undefined`, with the
    /// `getOwnPropertyDescriptor` trap. A proxy with no such trap answers from
    /// its target, which is what `Object.prototype.hasOwnProperty` must see:
    /// the proxy object itself stores no properties.
    pub(crate) fn own_property(&mut self, target: &Value, key: &str) -> Result<bool> {
        if let Some((t, handler)) = proxy_of(target) {
            if let Some(trap) = self.proxy_trap(&handler, "getOwnPropertyDescriptor")? {
                let d = self.invoke(Value::Undefined, trap, vec![t, Value::string(key)])?;
                return Ok(!matches!(d, Value::Undefined | Value::Null));
            }
            return self.own_property(&t, key);
        }
        if let Value::Object(o) = target {
            let b = o.borrow();
            if b.is_array {
                if key == "length" {
                    return Ok(true);
                }
                if let Ok(i) = key.parse::<usize>() {
                    return Ok(i < b.elements.len());
                }
            }
            if b.get(key).is_some() || b.get_accessor(key).is_some() || b.get_setter(key).is_some() {
                return Ok(true);
            }
        }
        Ok(self.ctx.has_prop(target, key))
    }

    /// `delete target[key]`, with the `deleteProperty` trap.
    pub(crate) fn delete_property(&mut self, target: &Value, key: &str) -> Result<()> {
        if let Some((t, handler)) = proxy_of(target) {
            self.ic = None;
            if let Some(trap) = self.proxy_trap(&handler, "deleteProperty")? {
                self.invoke(Value::Undefined, trap, vec![t, Value::string(key)])?;
                return Ok(());
            }
            return self.delete_property(&t, key);
        }
        if let Value::Object(o) = target {
            o.borrow_mut().delete(key);
        }
        Ok(())
    }

    /// Own keys (strings then symbols), with the `ownKeys` trap.
    pub(crate) fn own_keys(&mut self, target: &Value) -> Result<Vec<Value>> {
        if let Some((t, handler)) = proxy_of(target) {
            if let Some(trap) = self.proxy_trap(&handler, "ownKeys")? {
                return Ok(match self.invoke(Value::Undefined, trap, vec![t])? {
                    Value::Object(o) => o.borrow().elements.clone(),
                    _ => Vec::new(),
                });
            }
            return self.own_keys(&t);
        }
        let mut keys = object_keys(target);
        keys.extend(object_symbols(target));
        Ok(keys)
    }
}
