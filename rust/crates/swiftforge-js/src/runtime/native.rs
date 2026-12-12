//! The operations a native function needs from the engine it runs in (ADR 0076).
//!
//! `NativeFn` takes `&mut dyn NativeHost` and no longer names `Interpreter`, so
//! a family that builds a native function can live in its own crate. The
//! interpreter implements the contract; the calls are the ones the built-ins,
//! the member methods and the generator state already made on their argument.

use std::cell::RefCell;
use std::rc::Rc;

use crate::ast::{BinaryOp, Expr, Program};
use crate::error::{Error, Result};
use crate::value::{Object, Promise, PromiseState, Value};
use crate::Context;

use super::{Env, Interpreter, Microtask};

/// The contract and its forwarding implementation, from one list. A method that
/// takes `&mut self` and one that only reads are the two groups; the name is
/// the interpreter's, so a forwarder is one line. The fixed operations above the
/// list are the ones whose interpreter side is a field or a private entry point.
macro_rules! native_host {
    (
        @mut: $( $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty ),* ;
        @ref: $( $rname:ident($($rarg:ident: $rty:ty),*) -> $rret:ty ),* ;
    ) => {
        pub trait NativeHost {
            /// The realm's global scope.
            fn global(&self) -> &Env;
            /// The host page a native function may call back into.
            fn ctx(&self) -> &dyn Context;
            /// The module being evaluated, when there is one.
            fn current_module(&self) -> Option<&str>;
            /// Set the module being evaluated, returning the previous one.
            fn set_current_module(&mut self, module: Option<String>) -> Option<String>;
            /// Whether the call being made is `new`, so `BigInt()` can refuse it.
            fn native_construct(&self) -> bool;
            /// Queue a microtask: a thunk the engine runs after the script.
            fn enqueue(&mut self, task: Microtask);
            /// Resume a generator from a native callback (`next`, `throw`,
            /// `return`) and drive the promise it answered.
            fn drive_generator(
                &mut self,
                gen: Value,
                promise: Rc<RefCell<Promise>>,
                method: &str,
                arg: Value,
            ) -> Result<Value>;
            /// Whether the host runs its own work while a script awaits.
            fn pump_host_on_await(&self) -> bool;
            /// Turn the host pump on or off, returning the previous setting.
            fn set_pump_host_on_await(&mut self, on: bool) -> bool;
            /// The deadline of the microtask drain, when one is set.
            fn microtask_deadline(&self) -> Option<std::time::Instant>;
            /// Set the microtask deadline, answering the previous one.
            fn set_microtask_deadline(
                &mut self,
                deadline: Option<std::time::Instant>,
            ) -> Option<std::time::Instant>;
            /// `next`/`return`/`throw` on a generator object.
            fn resume_generator(
                &mut self,
                this: &Value,
                method: &str,
                args: Vec<Value>,
            ) -> Result<Value>;

            $( fn $name(&mut self $(, $arg: $ty)*) -> $ret; )*
            $( fn $rname(&self $(, $rarg: $rty)*) -> $rret; )*
        }

        impl NativeHost for Interpreter<'_> {
            fn global(&self) -> &Env {
                &self.global
            }

            fn ctx(&self) -> &dyn Context {
                self.ctx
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

            fn enqueue(&mut self, task: Microtask) {
                Interpreter::enqueue(self, task)
            }

            fn pump_host_on_await(&self) -> bool {
                self.pump_host_on_await
            }

            fn set_pump_host_on_await(&mut self, on: bool) -> bool {
                std::mem::replace(&mut self.pump_host_on_await, on)
            }

            fn microtask_deadline(&self) -> Option<std::time::Instant> {
                self.microtask_deadline
            }

            fn set_microtask_deadline(
                &mut self,
                deadline: Option<std::time::Instant>,
            ) -> Option<std::time::Instant> {
                std::mem::replace(&mut self.microtask_deadline, deadline)
            }

            fn drive_generator(
                &mut self,
                gen: Value,
                promise: Rc<RefCell<Promise>>,
                method: &str,
                arg: Value,
            ) -> Result<Value> {
                Interpreter::drive_generator(self, gen, promise, method, arg)
            }

            fn resume_generator(
                &mut self,
                this: &Value,
                method: &str,
                args: Vec<Value>,
            ) -> Result<Value> {
                Interpreter::resume_generator(self, this, method, args)
            }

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
        array_join(arr: &Rc<RefCell<Object>>, sep: &Value) -> Result<Value>;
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
