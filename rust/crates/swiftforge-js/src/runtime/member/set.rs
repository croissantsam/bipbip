use super::*;

impl<'a> Interpreter<'a> {

    /// Invoke a getter with a recursion guard. A getter that (directly or via a
    /// chain) re-enters itself would otherwise exhaust the native stack; bail
    /// with a catchable RangeError instead, naming the offending key.
    pub(crate)     fn invoke_getter(&mut self, this: Value, g: Value, key: &str) -> Result<Value> {
        let depth = GETTER_DEPTH.with(|c| {
            let d = c.get() + 1;
            c.set(d);
            d
        });
        if depth > 64 {
            GETTER_DEPTH.with(|c| c.set(c.get() - 1));
            if crate::debug_flag!("SF_DEBUG_GETTER") {
                eprintln!("GETTER-RECURSION key={key} depth={depth}");
            }
            return Err(Error::new(format!("RangeError: getter '{key}' recursion")));
        }
        let r = self.invoke(this, g, Vec::new());
        GETTER_DEPTH.with(|c| c.set(c.get() - 1));
        r
    }

    pub(crate)     fn drain_mutation_callbacks(&mut self) {
        // The queue is per thread, so it can hold another document's callback (a
        // frame's, drained here because this page drives the frame's loop).
        // Deliver only this document's, and put the rest back.
        let page = self.ctx.page_identity();
        for obs in take_pending_mutation_callbacks() {
            if crate::runtime::records::observer_page(&obs) != page {
                crate::runtime::records::requeue_pending_observer(obs);
                continue;
            }
            let Value::Object(obj) = &obs else { continue };
            let cb = obj.borrow().get("_cb").cloned().unwrap_or(Value::Undefined);
            if matches!(cb, Value::Undefined) {
                continue;
            }
            self.enqueue(Box::new(move |it| {
                let records = take_observer_records(&obs);
                if records.is_empty() {
                    // `takeRecords()` or `disconnect()` emptied the queue.
                    return Ok(());
                }
                let recs = Value::array(records);
                it.invoke(Value::Undefined, cb, vec![recs, obs])?;
                Ok(())
            }));
        }
    }

    pub(crate)     fn set_member(&mut self, o: &Value, key: &str, v: Value) -> Result<()> {
        self.profile.member_sets += 1;
        // A render inserts its children, then writes their properties. A
        // browser upgrades a custom element as it is inserted, so the write
        // reaches the class's accessor instead of leaving a plain property
        // behind; do the same before this write lands.
        if !self.settling_host {
            self.settling_host = true;
            let ctx = self.ctx;
            ctx.settle_host(self);
            self.settling_host = false;
        }
        // Proxy: the `set` trap decides; with no trap, forward to the target.
        // A trap may write the target, so cached reads are invalidated first.
        if let Some((target, handler)) = crate::runtime::proxy::proxy_of(o) {
            self.ic = None;
            if let Some(trap) = self.proxy_trap(&handler, "set")? {
                self.invoke(
                    Value::Undefined,
                    trap,
                    vec![target, Value::string(key), v, o.clone()],
                )?;
                return Ok(());
            }
            return self.set_member(&target, key, v);
        }
        if self.ctx.set_prop(o, key, v.clone()) {
            // A host write can land anywhere (a frame's `src` loads a document, a
            // `location.href` assignment navigates), so no cached member read is
            // valid any more.
            self.ic = None;
            // Passe 2: property writes can emit mutation records.
            self.drain_mutation_callbacks();
            return Ok(());
        }
        if let Value::Promise(p) = o {
            p.borrow_mut().props.insert(key.to_string(), v);
            return Ok(());
        }
        if let Value::Function(f) = o {
            // `F.prototype = obj` is the one write that is not a static
            // property: `new F()` builds the instance from that object, so
            // the assignment has to land in the same slot the constructor and
            // `instanceof` read. ES5-style inheritance (`Rgb.prototype = new
            // Color`) depends on it; a primitive value is ignored, as the
            // spec says.
            if key == "prototype" {
                if matches!(v, Value::Object(_) | Value::Function(_)) {
                    crate::runtime::fn_proto_set(f, v);
                    self.ic = None;
                }
                return Ok(());
            }
            crate::runtime::set_fn_prop(f, key, v);
            return Ok(());
        }
        if let Value::Object(obj) = o {
            // Invalidate the inline cache for this object (write barrier).
            if let Some((p, _, _, _)) = &self.ic {
                if *p == obj.borrow().uid {
                    self.ic = None;
                }
            }
            let mut obj_ref = obj.borrow_mut();
            // A frozen object ignores writes: properties, array elements,
            // `length` and `__proto__` alike (sloppy mode, so no TypeError).
            if obj_ref.frozen {
                return Ok(());
            }
            // A view over a `SharedArrayBuffer` writes the shared bytes, not an
            // element list: every other view sees the store as it lands.
            if obj_ref.shared.is_some() {
                if let Some(len) = crate::runtime::builtins::shared_memory::shared_length(&obj_ref) {
                    if let Ok(idx) = key.parse::<usize>() {
                        if idx < len
                            && crate::runtime::builtins::shared_memory::shared_store(&obj_ref, idx, &v)
                        {
                            return Ok(());
                        }
                    }
                    // `length` and an out-of-range index are not writable on a
                    // typed array: the store is ignored, as for a fixed-length
                    // view in a browser.
                    if key == "length" || key.parse::<usize>().is_ok() {
                        return Ok(());
                    }
                }
            }
            if obj_ref.is_array {
                if key == "length" {
                    let n = v.to_number().max(0.0) as usize;
                    obj_ref.elements.resize(n, Value::Undefined);
                    return Ok(());
                }
                if let Ok(idx) = key.parse::<usize>() {
                    if idx >= obj_ref.elements.len() {
                        obj_ref.elements.resize(idx + 1, Value::Undefined);
                    }
                    // Typed arrays coerce on store (`Uint8Array` wraps modulo
                    // 256, `Uint8ClampedArray` clamps, …); plain arrays keep v.
                    obj_ref.elements[idx] =
                        crate::runtime::builtins::coerce_typed_element(&obj_ref.class, v)?;
                    return Ok(());
                }
            }
            if key == "__proto__" {
                obj_ref.proto = if matches!(v, Value::Null | Value::Undefined) { None } else { Some(v.clone()) };
                return Ok(());
            }
            // An accessor setter wins over a data write: `el.todoList = x` must
            // run the class's setter (a reactive property lives there), not
            // leave an own data property behind.
            let setter = {
                let own = obj_ref.get_setter(key).cloned();
                if own.is_some() {
                    own
                } else {
                    let mut found = None;
                    let mut cur = obj_ref.proto.clone();
                    for _ in 0..100 {
                        let Some(Value::Object(p)) = cur else { break };
                        let pb = p.borrow();
                        if let Some(s) = pb.get_setter(key).cloned() {
                            found = Some(s);
                            break;
                        }
                        // A getter-only accessor shadows data but has no setter:
                        // the write is ignored, as in a browser (sloppy mode).
                        if pb.get_accessor(key).is_some() {
                            break;
                        }
                        cur = pb.proto.clone();
                    }
                    found
                }
            };
            if let Some(setter) = setter {
                drop(obj_ref);
                self.invoke(o.clone(), setter, vec![v])?;
                return Ok(());
            }
            let is_window = obj_ref.get("__isWindow").map(|w| matches!(w, Value::Bool(true))).unwrap_or(false);
            obj_ref.set(key, v.clone());
            drop(obj_ref);
            if is_window {
                let scope = self
                    .ctx
                    .global_scope_for(o)
                    .unwrap_or_else(|| self.global.clone());
                scope.borrow_mut().define(key.to_string(), v);
            }
            return Ok(());
        }
        Ok(())
    }
}
