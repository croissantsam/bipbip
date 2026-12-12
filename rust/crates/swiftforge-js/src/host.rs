//! The operations a native function needs from the engine it runs in (ADR 0076).
//!
//! Why here: `NativeFn` holds `&mut dyn NativeHost`, so the value model names
//! this trait. It lives beside the value model, not in `runtime`, so `value.rs`
//! names no interpreter type and the two can move to their own crate together
//! (ADR 0076 step 4). `runtime::native` re-exports it, so every existing path
//! keeps resolving.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use crate::ast::{BinaryOp, Expr, Program};
use crate::env::Env;
use crate::error::{Error, Result};
use crate::runtime::{Interpreter, Microtask};
use crate::value::{Object, Promise, PromiseState, Value};

/// The contract and its forwarding implementation, from one list.
///
/// `@field` generates the get/set pair for a `Copy` interpreter field, with the
/// setter answering the previous value. `@mut` and `@ref` forward to an
/// interpreter method of the same name, so a forwarder is one line. The fixed
/// operations above the lists are the ones that read a field without a setter
/// or narrow it (`current_module`) or ask the host page.
macro_rules! native_host {
    (
        @field: $( $fname:ident / $sname:ident : $fty:ty ),* ;
        @mut: $( $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty ),* ;
        @ref: $( $rname:ident($($rarg:ident: $rty:ty),*) -> $rret:ty ),* ;
    ) => {
        pub trait NativeHost {
            /// The realm's global scope.
            fn global(&self) -> &Env;
            /// The page's source text for a module specifier, when it serves
            /// modules.
            fn module_source(&self, spec: &str) -> Option<String>;
            /// Identity of the document this context serves, unique for the
            /// life of the thread (mutation observers compare it).
            fn page_identity(&self) -> usize;
            /// The module being evaluated, when there is one.
            fn current_module(&self) -> Option<&str>;
            /// Set the module being evaluated, returning the previous one.
            fn set_current_module(&mut self, module: Option<String>) -> Option<String>;
            /// Whether the call being made is `new`, so `BigInt()` can refuse it.
            fn native_construct(&self) -> bool;
            /// Report an error no script can catch: one thrown out of a
            /// listener or a microtask. The host records it (browser console),
            /// so the page's failure is visible instead of silent.
            fn report_error(&self, message: &str);

            $(
                fn $fname(&self) -> $fty;
                fn $sname(&mut self, value: $fty) -> $fty;
            )*
            $( fn $name(&mut self $(, $arg: $ty)*) -> $ret; )*
            $( fn $rname(&self $(, $rarg: $rty)*) -> $rret; )*
        }

        impl NativeHost for Interpreter<'_> {
            fn global(&self) -> &Env {
                &self.global
            }

            fn module_source(&self, spec: &str) -> Option<String> {
                self.ctx.get_module_source(spec)
            }

            fn page_identity(&self) -> usize {
                self.ctx.page_identity()
            }

            fn current_module(&self) -> Option<&str> {
                self.current_module.as_deref()
            }

            fn set_current_module(&mut self, module: Option<String>) -> Option<String> {
                std::mem::replace(&mut self.current_module, module)
            }

            fn native_construct(&self) -> bool {
                self.native_construct
            }

            fn report_error(&self, message: &str) {
                self.ctx.report_error(message);
            }

            $(
                fn $fname(&self) -> $fty {
                    self.$fname
                }

                fn $sname(&mut self, value: $fty) -> $fty {
                    std::mem::replace(&mut self.$fname, value)
                }
            )*
            $(
                fn $name(&mut self $(, $arg: $ty)*) -> $ret {
                    Interpreter::$name(self $(, $arg)*)
                }
            )*
            $(
                fn $rname(&self $(, $rarg: $rty)*) -> $rret {
                    Interpreter::$rname(self $(, $rarg)*)
                }
            )*
        }
    };
}

native_host! {
    @field:
        pump_host_on_await / set_pump_host_on_await: bool,
        microtask_deadline / set_microtask_deadline: Option<Instant>;
    @mut:
        invoke(this: Value, f: Value, args: Vec<Value>) -> Result<Value>,
        call(f: Value, args: Vec<Value>) -> Result<Value>,
        call_with_this(this: Value, f: Value, args: Vec<Value>) -> Result<Value>,
        construct(f: Value, args: Vec<Value>) -> Result<Value>,
        construct_with_new_target(f: Value, args: Vec<Value>, new_target: Option<Value>) -> Result<Value>,
        eval(expr: &Expr, env: &Env) -> Result<Value>,
        eval_source_value(arg: Option<Value>, env: &Env) -> Result<Value>,
        eval_module_cached(source: &str, url: &str) -> Result<Value>,
        get_member(o: &Value, key: &str) -> Result<Value>,
        set_member(o: &Value, key: &str, v: Value) -> Result<()>,
        delete_property(target: &Value, key: &str) -> Result<()>,
        own_property(target: &Value, key: &str) -> Result<bool>,
        own_keys(target: &Value) -> Result<Vec<Value>>,
        property_in(target: &Value, key: &str) -> Result<bool>,
        property_key(v: &Value) -> Result<String>,
        arg_key(args: &[Value], idx: usize) -> Result<String>,
        to_primitive(v: &Value, prefer_string: bool) -> Result<Value>,
        to_number_primitive(v: &Value) -> Result<Value>,
        binary_values(op: BinaryOp, l: &Value, r: &Value) -> Result<Value>,
        add_values(l: &Value, r: &Value) -> Result<Value>,
        resolve_promise(promise: Rc<RefCell<Promise>>, value: Value) -> Result<()>,
        reject_promise(promise: Rc<RefCell<Promise>>, value: Value) -> Result<()>,
        attach_reaction(promise: Rc<RefCell<Promise>>, ok: Value, err: Value) -> (),
        promise_then_chain(p: Rc<RefCell<Promise>>, on_f: Value, on_r: Value, chained: Rc<RefCell<Promise>>) -> (),
        promise_member(p: &Rc<RefCell<Promise>>, key: &str) -> Result<Value>,
        run_reaction(state: PromiseState, handler: Value, value: Value, chained: Rc<RefCell<Promise>>) -> (),
        await_value(v: Value) -> Result<Value>,
        take_error_value(e: &Error) -> Value,
        set_module_url(url: Option<String>) -> (),
        define_global(name: &str, value: Value) -> (),
        host_get_member(o: &Value, key: &str) -> Result<Value>,
        set_function_property(f: &Value, key: &str, v: Value) -> Result<()>,
        mark_custom_element(ctor: &Value, tag: &str) -> (),
        run_with_this(program: &Program, this: Value) -> Result<Value>,
        drain_microtasks() -> Result<()>,
        dispatch_event(target: Value, event: Value) -> Result<Value>,
        drain_mutation_callbacks() -> (),
        array_join(arr: &Rc<RefCell<Object>>, sep: &Value) -> Result<Value>,
        enqueue(task: Microtask) -> (),
        drive_generator(gen: Value, promise: Rc<RefCell<Promise>>, method: &str, arg: Value) -> Result<Value>,
        resume_generator(this: &Value, method: &str, args: Vec<Value>) -> Result<Value>;
    @ref:
        resolve_specifier(spec: &str) -> String,
        prototype_of(o: &Rc<RefCell<Object>>) -> Value,
        instanceof_value(l: &Value, r: &Value) -> bool,
        new_promise() -> Rc<RefCell<Promise>>,
        is_builtin_eval(f: &Value) -> bool,
        set_last(v: Value) -> (),
        stack_frames(n: usize) -> Vec<String>,
        call_depth() -> usize;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::PromiseState;

    struct NoCtx;
    impl crate::Context for NoCtx {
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

    /// Build a native function the way every caller does, then run it: the
    /// closure sees the contract, not the interpreter.
    fn native<F: Fn(&mut dyn NativeHost, Value, Vec<Value>) -> Result<Value> + 'static>(
        f: F,
    ) -> Value {
        Value::Function(crate::runtime::gc::function(
            crate::value::Function::Native(Box::new(f)),
        ))
    }

    /// Why: the contract is only a seam if a `Function::Native` closure reaches
    /// the interpreter through it. A member read and a promise go through both
    /// halves, and the global scope comes back by reference.
    #[test]
    fn a_native_function_reaches_the_interpreter_through_the_contract() {
        let ctx = NoCtx;
        let mut it = Interpreter::new(&ctx);
        let o = Value::object();
        o.as_object().borrow_mut().set("k", Value::Number(7.0));
        let f = native(|host, _this, args| {
            let o = args.first().cloned().unwrap_or(Value::Undefined);
            host.get_member(&o, "k")
        });
        let v = it
            .invoke(Value::Undefined, f, vec![o])
            .expect("call failed");
        assert_eq!(v.to_number(), 7.0);
        assert!(NativeHost::global(&it).borrow().get("Object").is_some());
        assert!(!NativeHost::native_construct(&it));
        let p = NativeHost::new_promise(&it);
        assert_eq!(p.borrow().state, PromiseState::Pending);
    }
}
