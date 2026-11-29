//! End-to-end JS evaluation tests using a minimal host context.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Object, Value};

/// A trivial context with a `console.log` capture and a mutable global.
struct TestCtx {
    logs: Rc<RefCell<Vec<String>>>,
}

impl Context for TestCtx {
    fn get_global(&self, name: &str) -> Option<Value> {
        match name {
            "console" => {
                let logs = self.logs.clone();
                let obj = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
                let logs2 = logs.clone();
                obj.as_object().borrow_mut().set(
                    "log",
                    Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                        move |_i, _this, args| {
                            let parts: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                            logs2.borrow_mut().push(parts.join(" "));
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                let _ = logs;
                Some(obj)
            }
            _ => None,
        }
    }

    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(&self, _this: &Value, _method: &str, _args: Vec<Value>) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn eval(src: &str) -> Value {
    let logs = Rc::new(RefCell::new(Vec::new()));
    let ctx = TestCtx { logs };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

fn eval_num(src: &str) -> f64 {
    eval(src).to_number()
}

#[test]
fn arithmetic() {
    assert_eq!(eval_num("1 + 2 * 3"), 7.0);
    assert_eq!(eval_num("(1 + 2) * 3"), 9.0);
    assert_eq!(eval_num("10 / 4"), 2.5);
    assert_eq!(eval_num("-5 + 2"), -3.0);
}

#[test]
fn variables_and_scope() {
    assert_eq!(eval_num("let x = 5; x + 1"), 6.0);
    assert_eq!(eval_num("var y = 2; y = y + 3; y"), 5.0);
}

#[test]
fn functions_and_closures() {
    assert_eq!(eval_num("function add(a,b){ return a+b; } add(3,4)"), 7.0);
    // Closure counter.
    let v = eval(
        "function make(){ let n = 0; return function(){ n = n + 1; return n; }; } \
         let c = make(); c(); c(); c();",
    );
    assert_eq!(v.to_number(), 3.0);
}

#[test]
fn control_flow() {
    assert_eq!(eval_num("let s = 0; for (let i = 0; i < 5; i = i + 1) { s = s + i; } s"), 10.0);
    assert_eq!(eval_num("let x = 0; while (x < 3) { x = x + 1; } x"), 3.0);
}

#[test]
fn arrays_and_objects() {
    assert_eq!(eval_num("let a = [10,20,30]; a[1]"), 20.0);
    assert_eq!(eval_num("let a = [1,2,3]; a.length"), 3.0);
    assert_eq!(eval("let o = {x: 5}; o.x").to_number(), 5.0);
    assert_eq!(eval("let o = {x: 5}; o['x']").to_number(), 5.0);
}

#[test]
fn strings_and_equality() {
    assert_eq!(eval("'a' + 'b'").to_string(), "ab");
    assert_eq!(eval("1 === 1").to_string(), "true");
    assert_eq!(eval("1 == '1'").to_string(), "true");
    assert_eq!(eval("1 === '1'").to_string(), "false");
}

#[test]
fn ternary_and_logical() {
    assert_eq!(eval_num("true ? 10 : 20"), 10.0);
    assert_eq!(eval_num("0 || 5"), 5.0);
    assert_eq!(eval_num("3 && 7"), 7.0);
}

#[test]
fn console_log_captured() {
    let logs = Rc::new(RefCell::new(Vec::new()));
    let ctx = TestCtx { logs: logs.clone() };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse("console.log('hello', 42);").unwrap();
    interp.run(&prog).unwrap();
    assert_eq!(logs.borrow().join("|"), "hello 42");
}

#[test]
fn new_object() {
    let v = eval("function P(){ this.x = 9; } let p = new P(); p.x");
    assert_eq!(v.to_number(), 9.0);
}

#[test]
fn recursion() {
    assert_eq!(
        eval_num("function f(n){ if (n <= 1) return 1; return n * f(n-1); } f(5)"),
        120.0
    );
}

#[test]
fn parse_speedometer_issues() {
    // Issue 1: 1..toString (numeric literal property access)
    swiftforge_js::parse("1..toString").expect("1..toString should parse");
    
    // Issue 2: /()??/ (regex with ??)
    swiftforge_js::parse("/()??/").expect("/()??/ should parse");
    
    // Issue 3: Arrow with destructured params and comma
    swiftforge_js::parse("([ak, av], [bk, bv]) => reduce(av, bv)").expect("arrow with destructured params and comma");
    
    // Issue 4: from as property/identifier
    swiftforge_js::parse("const {from} = obj").expect("from as destructuring property");
    swiftforge_js::parse("const from = 1").expect("from as variable name");
    swiftforge_js::parse("obj.from").expect("from as property access");
    
    // Issue 5: Ternary with numeric literal (e.g., n.sensitive?.25:0 -> n.sensitive ? .25 : 0)
    swiftforge_js::parse("n.sensitive ? .25 : 0").expect("ternary with numeric literal");
    swiftforge_js::parse("void 0===u ? .8 : u").expect("ternary with numeric literal 2");
    
    // Issue 6: Arrow with destructured params (different form)
    swiftforge_js::parse("({a, b}, c) => {}").expect("arrow with object destructured param and comma");
}

