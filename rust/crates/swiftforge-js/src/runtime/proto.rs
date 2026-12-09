use super::*;
use std::rc::Weak;

/// A function's static properties or accessors.
type Bucket = Rc<RefCell<HashMap<String, Value>>>;

/// Everything the engine remembers about a function outside its own value: the
/// prototype object `X.prototype` answers, the statics and the accessors. One
/// entry per function, so a function's death is one lookup and one removal.
#[derive(Default)]
struct FnEntry {
    proto: Option<Value>,
    props: Option<Bucket>,
    getters: Option<Bucket>,
    /// `Object.setPrototypeOf(Child, Parent)` on a class: the function whose
    /// statics `Child` inherits, as a browser's `[[Prototype]]` link gives it.
    static_parent: Option<Value>,
}

thread_local! {
    /// Function tables keyed by the function's address. Each entry carries a
    /// `Weak` owner, so an entry that somehow outlived its function can never
    /// answer for a different function that lands on the same address.
    static TABLES: RefCell<HashMap<usize, (Weak<Function>, FnEntry)>> =
        RefCell::new(HashMap::new());
    /// Addresses whose owner died while the table was being mutated. Removing
    /// them right there would re-enter the borrowed table, so the next access
    /// finishes the job.
    static PENDING_FORGET: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    /// Cheap "anything queued?" flag, so the hot lookups do not touch the vector.
    static PENDING_ANY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Take a function's entry out of the table. Called from its `Drop`, so a dead
/// function leaves nothing behind: no table growth, no next interpreter and no
/// scan is needed to get rid of it. When the table is busy (the value being
/// dropped is what killed the function), the address is queued and
/// [`drain_pending`] removes it on the next access.
pub(crate) fn forget_function(ptr: usize) {
    let idle = TABLES
        .try_with(|t| match t.try_borrow_mut() {
            Ok(mut t) => {
                t.remove(&ptr);
                true
            }
            Err(_) => false,
        })
        .unwrap_or(true); // thread storage already gone: nothing to do
    if !idle {
        let _ = PENDING_FORGET.try_with(|p| p.borrow_mut().push(ptr));
        let _ = PENDING_ANY.try_with(|any| any.set(true));
    }
}

/// Run the removals `forget_function` had to defer. One flag check when nothing
/// is queued, so a table access pays nothing for the mechanism.
fn drain_pending() {
    if !PENDING_ANY.try_with(|any| any.get()).unwrap_or(false) {
        return;
    }
    let queued: Vec<usize> = PENDING_FORGET
        .try_with(|p| p.borrow_mut().drain(..).collect())
        .unwrap_or_default();
    let _ = PENDING_ANY.try_with(|any| any.set(false));
    for ptr in queued {
        let _ = TABLES.try_with(|t| {
            if let Ok(mut t) = t.try_borrow_mut() {
                t.remove(&ptr);
            }
        });
    }
}

/// Change the live entry of `f`, creating it — or replacing one whose function
/// has died — first. Every write path goes through here, so an entry is never
/// half-created: filling one field keeps the others.
fn with_entry_mut<R>(f: &Rc<Function>, run: impl FnOnce(&mut FnEntry) -> R) -> R {
    drain_pending();
    let ptr = Rc::as_ptr(f) as usize;
    TABLES.with(|t| {
        let mut t = t.borrow_mut();
        let live = matches!(t.get(&ptr), Some((w, _)) if w.strong_count() > 0);
        if !live {
            t.remove(&ptr);
            t.insert(ptr, (Rc::downgrade(f), FnEntry::default()));
        }
        run(&mut t.get_mut(&ptr).expect("entry was just ensured").1)
    })
}

/// Read from the live entry of `ptr`, if the function it belongs to is alive.
fn entry_value(ptr: usize, get: impl FnOnce(&FnEntry) -> Option<Value>) -> Option<Value> {
    TABLES.with(|t| match t.borrow().get(&ptr) {
        Some((w, e)) if w.strong_count() > 0 => get(e),
        _ => None,
    })
}

/// The bucket `slot` names, created on first use.
fn bucket(f: &Rc<Function>, slot: fn(&mut FnEntry) -> &mut Option<Bucket>) -> Bucket {
    with_entry_mut(f, |e| {
        slot(e).get_or_insert_with(|| Rc::new(RefCell::new(HashMap::new()))).clone()
    })
}

/// The static-property bucket of `f`, created on first use (`Number`'s statics
/// are filled through it).
pub(crate) fn fn_props_bucket(f: &Rc<Function>) -> Bucket {
    bucket(f, |e| &mut e.props)
}

/// The prototype object `X.prototype` answers, created on first use.
pub(crate) fn fn_proto_get_or_create(f: &Rc<Function>) -> Value {
    with_entry_mut(f, |e| e.proto.get_or_insert_with(Value::object).clone())
}

pub(crate) fn fn_proto_get(f: &Value) -> Option<Value> {
    drain_pending();
    match f {
        Value::Function(rc) => entry_value(Rc::as_ptr(rc) as usize, |e| e.proto.clone()),
        _ => None,
    }
}

/// Install `v` as `f`'s prototype object, replacing the empty one
/// `fn_proto_get_or_create` would create, so `f.prototype` is `v` and an instance
/// built with `v` as its prototype reports that same object.
pub(crate) fn fn_proto_set(f: &Rc<Function>, v: Value) {
    with_entry_mut(f, |e| e.proto = Some(v));
}

/// Set a static property on a function value (`Object.assign(fn, {...})`, the
/// statics of a class): the table member access consults.
pub(crate) fn set_fn_prop(f: &Rc<Function>, key: &str, v: Value) {
    fn_props_bucket(f).borrow_mut().insert(key.to_string(), v);
}

/// The static property `key` of `f`, if the function is alive and has one.
pub(crate) fn fn_prop(f: &Rc<Function>, key: &str) -> Option<Value> {
    drain_pending();
    entry_value(Rc::as_ptr(f) as usize, |e| {
        e.props.as_ref().and_then(|b| b.borrow().get(key).cloned())
    })
}

/// The string names of a function's own statics and accessors, so
/// `Object.getOwnPropertyNames(fn)` lists them. core-js copies a constructor's
/// own properties onto a wrapper (`Object.getOwnPropertyNames(Symbol)`), and a
/// static it cannot list is a static the wrapper loses.
pub(crate) fn fn_prop_names(f: &Rc<Function>) -> Vec<String> {
    drain_pending();
    let ptr = Rc::as_ptr(f) as usize;
    TABLES.with(|t| match t.borrow().get(&ptr) {
        Some((w, e)) if w.strong_count() > 0 => {
            let mut keys: Vec<String> = Vec::new();
            if let Some(b) = e.props.as_ref() {
                keys.extend(b.borrow().keys().cloned());
            }
            if let Some(b) = e.getters.as_ref() {
                keys.extend(b.borrow().keys().cloned());
            }
            keys
        }
        _ => Vec::new(),
    })
}

/// Link a class to its parent, so `Child.staticMember` resolves through it.
/// `None` clears the link (`Object.setPrototypeOf(Child, null)`).
pub(crate) fn set_fn_static_parent(f: &Rc<Function>, parent: Option<Value>) {
    with_entry_mut(f, |e| e.static_parent = parent);
}

/// The class `f` inherits its statics from, if any.
pub(crate) fn fn_static_parent(f: &Rc<Function>) -> Option<Value> {
    drain_pending();
    entry_value(Rc::as_ptr(f) as usize, |e| e.static_parent.clone())
}

/// Set an accessor on a function value (`static get x(){}` on a class).
pub(crate) fn set_fn_getter(f: &Rc<Function>, key: &str, getter: Value) {
    bucket(f, |e| &mut e.getters).borrow_mut().insert(key.to_string(), getter);
}

/// The accessor installed on a function value for `key`, if any.
pub(crate) fn fn_getter(f: &Rc<Function>, key: &str) -> Option<Value> {
    drain_pending();
    entry_value(Rc::as_ptr(f) as usize, |e| {
        e.getters.as_ref().and_then(|b| b.borrow().get(key).cloned())
    })
}

/// Push the values a function's table entry holds strongly — its prototype
/// object, its statics and its accessors — into `out`, which the caller owns.
/// The collector treats them as edges of the function — they live and die with
/// it, because `Drop for Function` removes the entry — so a class whose prototype
/// holds its methods is collectable as one cluster. Cloning them here is safe:
/// the collector reads every strong count before it enumerates any edge.
///
/// `out` is a caller buffer and is not cleared here: a collection pass reuses one
/// `Vec` across every candidate, so enumerating a heap of functions costs no
/// allocation at all.
pub(crate) fn push_fn_entry_values(f: &Rc<Function>, out: &mut Vec<Value>) {
    drain_pending();
    let ptr = Rc::as_ptr(f) as usize;
    TABLES.with(|t| {
        let Ok(t) = t.try_borrow() else { return };
        let Some((owner, entry)) = t.get(&ptr) else { return };
        if owner.strong_count() == 0 {
            return;
        }
        if let Some(proto) = &entry.proto {
            out.push(proto.clone());
        }
        if let Some(parent) = &entry.static_parent {
            out.push(parent.clone());
        }
        for bucket in [&entry.props, &entry.getters].into_iter().flatten() {
            if let Ok(bucket) = bucket.try_borrow() {
                for v in bucket.values() {
                    out.push(v.clone());
                }
            }
        }
    });
}

pub(crate) fn module_get(exports: &Value, name: &str) -> Value {
    if let Value::Object(o) = exports {
        if let Some(v) = o.borrow().get(name) {
            return v.clone();
        }
        // CJS interop: `import X from '...'` with no default -> the namespace.
        if name == "default" {
            return exports.clone();
        }
    }
    Value::Undefined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native() -> Rc<Function> {
        crate::runtime::gc::function(Function::Native(Box::new(|_, _, _| Ok(Value::Undefined))))
    }

    /// A function's prototype, statics and accessors go when the function goes:
    /// no growth of the table and no next interpreter are needed for that.
    #[test]
    fn dropping_a_function_takes_its_tables_with_it() {
        let f = native();
        let proto = fn_proto_get_or_create(&f);
        proto.as_object().borrow_mut().set("marker", Value::Bool(true));
        set_fn_prop(&f, "staticMarker", Value::Bool(true));
        set_fn_getter(&f, "accessorMarker", Value::Bool(true));
        let addr = Rc::as_ptr(&f) as usize;
        drop(f);

        assert!(!TABLES.with(|t| t.borrow().contains_key(&addr)));
    }

    /// A function that reuses a dead one's address starts with its own tables
    /// instead of reading the dead one's.
    #[test]
    fn a_function_reusing_an_address_gets_its_own_tables() {
        let first = native();
        let proto = fn_proto_get_or_create(&first);
        proto.as_object().borrow_mut().set("marker", Value::Bool(true));
        set_fn_prop(&first, "staticMarker", Value::Bool(true));
        drop(first);

        for _ in 0..64 {
            let second = native();
            let fresh = fn_proto_get_or_create(&second);
            assert!(fresh.as_object().borrow().get("marker").is_none());
            assert!(fn_prop(&second, "staticMarker").is_none());
        }
    }

    /// A function killed while the table is being mutated (the entry dropped is
    /// what holds it) is queued rather than removed re-entrantly, and the next
    /// table access finishes the removal.
    #[test]
    fn a_drop_during_table_maintenance_is_finished_by_the_next_access() {
        let inner = native();
        set_fn_prop(&inner, "innerMarker", Value::Bool(true));
        let inner_addr = Rc::as_ptr(&inner) as usize;

        let outer = native();
        set_fn_prop(&outer, "holder", Value::Function(inner.clone()));
        drop(inner); // still alive: `outer`'s bucket holds it

        drop(outer); // kills `inner` while the table is borrowed
        assert!(
            PENDING_ANY.with(|any| any.get()),
            "the drop was not deferred"
        );
        assert!(TABLES.with(|t| t.borrow().contains_key(&inner_addr)));

        // Any table access runs the queue.
        let other = native();
        let _ = fn_proto_get_or_create(&other);
        assert!(!PENDING_ANY.with(|any| any.get()));
        assert!(!TABLES.with(|t| t.borrow().contains_key(&inner_addr)));
    }

    /// A context with no globals: these tests only need the language.
    struct NoCtx;
    impl Context for NoCtx {
        fn get_global(&self, _name: &str) -> Option<Value> {
            None
        }
        fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
            None
        }
        fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
            false
        }
        fn call_method(
            &self,
            _this: &Value,
            _method: &str,
            _args: Vec<Value>,
        ) -> Option<crate::Result<Value>> {
            None
        }
    }

    fn table_len() -> usize {
        TABLES.with(|t| t.borrow().len())
    }

    /// A constructor made and dropped inside a call leaves nothing behind: the
    /// frame that declares it and the function it holds are garbage together,
    /// not two live halves of a cycle.
    #[test]
    fn ephemeral_constructors_leave_no_table_entries() {
        let ctx = NoCtx;
        let mut interp = Interpreter::new(&ctx);
        let prog = crate::parse(
            "function make(){ function C(){} C.prototype.marker = 1; } \
             for (let i = 0; i < 200; i++) make();",
        )
        .expect("parse");
        let before = table_len();
        interp.run(&prog).expect("run");
        // The table entry goes when the function goes, and a function bound in
        // the frame that closes over it is reclaimed by the cycle collector, not
        // by `Drop` at the end of the call: 200 constructors are 200 containers,
        // far below the collection threshold this interpreter runs with.
        interp.collect_garbage();
        let growth = table_len() as isize - before as isize;
        assert_eq!(growth, 0, "200 dead constructors left {growth} table entries");
    }

    /// A constructor that escaped its frame still closes over it — its own
    /// name and the helpers the frame binds — so breaking the cycle must not
    /// strip the frame of a function something outside still needs.
    #[test]
    fn a_constructor_that_escaped_its_frame_still_works() {
        let ctx = NoCtx;
        let mut interp = Interpreter::new(&ctx);
        let prog = crate::parse(
            "function make(){ function helper(n){ return n + 1; } \
             function C(n){ this.n = helper(n); } return C; } \
             const K = make(); for (let i = 0; i < 50; i++) make(); new K(41).n;",
        )
        .expect("parse");
        assert_eq!(interp.run(&prog).expect("run").to_number(), 42.0);
    }
}
