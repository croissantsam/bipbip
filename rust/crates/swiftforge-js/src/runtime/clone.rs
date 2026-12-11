use super::*;

/// Recursively flatten an array up to `depth` levels into `out`.
pub(crate) fn flat_helper(items: &[Value], depth: usize, out: &mut Vec<Value>) {
    for v in items {
        if depth > 0 {
            if let Value::Object(o) = v {
                let o = o.borrow();
                if o.is_array {
                    flat_helper(&o.elements, depth - 1, out);
                    continue;
                }
            }
        }
        out.push(v.clone());
    }
}

/// Deep-clone a value for structuredClone (handles plain objects, arrays,
/// primitives, and promises by returning the same promise).
pub(crate) fn structured_clone_value(
    _it: &mut dyn crate::runtime::native::NativeHost,
    v: &Value,
) -> Value {
    match v {
        // A BigInt is immutable, so a clone shares it.
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::BigInt(_) | Value::String(_) | Value::Symbol(_, _) => v.clone(),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let mut out = Vec::new();
                for el in &o.elements {
                    out.push(structured_clone_value_dummy(el));
                }
                Value::array(out)
            } else {
                let mut obj = Value::object();
                if let Value::Object(o2) = &obj {
                    let mut o2 = o2.borrow_mut();
                    for (k, val) in o.ordered() {
                        o2.set(&k, structured_clone_value_dummy(&val));
                    }
                }
                obj
            }
        }
        Value::Function(_) | Value::Promise(_) => v.clone(),
    }
}

/// Shallow clone helper for structuredClone (primitives and known types only).
pub(crate) fn structured_clone_value_dummy(v: &Value) -> Value {
    match v {
        // A BigInt is immutable, so a clone shares it.
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::BigInt(_) | Value::String(_) | Value::Symbol(_, _) => v.clone(),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let mut out = Vec::new();
                for el in &o.elements {
                    out.push(structured_clone_value_dummy(el));
                }
                Value::array(out)
            } else {
                let mut obj = Value::object();
                if let Value::Object(o2) = &obj {
                    let mut o2 = o2.borrow_mut();
                    for (k, val) in o.ordered() {
                        o2.set(&k, structured_clone_value_dummy(&val));
                    }
                }
                obj
            }
        }
        _ => v.clone(),
    }
}

/// Simple xorshift-based pseudo-random numbers for crypto.randomUUID.
thread_local! {
    pub(crate) static UUID_COUNTER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(crate) fn uuid_random_u64() -> u64 {
    UUID_COUNTER.with(|c| {
        let mut n = c.get().wrapping_add(0x9E3779B97F4A7C15);
        n ^= n >> 30;
        n = n.wrapping_mul(0xBF58476D1CE4E5B9);
        n ^= n >> 27;
        n = n.wrapping_mul(0x94D049BB133111EB);
        n ^= n >> 31;
        c.set(n);
        n
    })
}


/// Queue `record` on every registered MutationObserver whose `observe()`
/// options accept it, and mark those observers as needing a (batched) callback.
///
/// `page` is the identity of the document the mutation happened in
/// (`Context::page_identity`). Node ids collide between documents — a page and
/// the frame document that replaced it both start at 0 — so the page decides
/// which observers may see the record, before any node comparison.
pub fn notify_mutation(page: usize, record: Value) {
    let rtype = record_type(&record);
    let rec_target = record_target(&record);
    let attr_name = record_attr_name(&record);
    let ancestors = record_ancestors(&record);

    let obs: Vec<Value> = MUTATION_OBSERVERS.with(|m| m.borrow().clone());
    for o in obs {
        let Value::Object(obj) = &o else { continue };
        if observer_page(&o) != page {
            continue;
        }

        // Find the `observe()` entry that matches this record.
        let matched = {
            let borrowed = obj.borrow();
            let Some(Value::Object(observed)) = borrowed.get("_observed") else {
                continue;
            };
            let entries = observed.borrow().elements.clone();
            entries.into_iter().find(|e| entry_accepts(e, &rtype, &rec_target, &attr_name, &ancestors))
        };
        let Some(entry) = matched else { continue };

        let cb = obj.borrow().get("_cb").cloned().unwrap_or(Value::Undefined);
        if matches!(cb, Value::Undefined) {
            continue;
        }

        // `oldValue` is only populated for observers that asked for it.
        let wants_old = match rtype.as_str() {
            "attributes" => entry_flag(&entry, "attributeOldValue"),
            "characterData" => entry_flag(&entry, "characterDataOldValue"),
            _ => false,
        };
        let queued = record_for_observer(&record, wants_old);

        if let Some(Value::Object(r)) = obj.borrow().get("_records").cloned() {
            r.borrow_mut().elements.push(queued);
        }

        let ptr = Rc::as_ptr(obj) as usize;
        PENDING_MUTATION_OBSERVERS.with(|p| {
            let mut p = p.borrow_mut();
            let queued_already = p
                .iter()
                .any(|o| matches!(o, Value::Object(x) if Rc::as_ptr(x) as usize == ptr));
            if !queued_already {
                p.push(o.clone());
            }
        });
    }
}
