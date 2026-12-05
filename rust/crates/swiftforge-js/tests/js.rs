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
fn freeze_blocks_writes_and_is_reported_by_is_frozen() {
    assert_eq!(eval("Object.isFrozen({})").to_string(), "false");
    assert_eq!(eval("let o = {a: 1}; Object.isFrozen(Object.freeze(o))").to_string(), "true");
    // An existing property cannot be rewritten, and a new one cannot be added.
    assert_eq!(eval_num("let o = {a: 1}; Object.freeze(o); o.a = 2; o.a"), 1.0);
    assert_eq!(eval("let o = {a: 1}; Object.freeze(o); o.b = 3; o.b").to_string(), "undefined");
    // Deleting is ignored too, and the freeze applies to array elements.
    assert_eq!(eval("let o = {a: 1}; Object.freeze(o); delete o.a; o.a").to_string(), "1");
    assert_eq!(eval_num("let a = [1]; Object.freeze(a); a[0] = 9; a[0]"), 1.0);
    // Writes from inside the engine (`Object.assign` writes straight into the
    // target's property map) are ignored too, and so are new keys.
    assert_eq!(eval_num("let o = {a: 1}; Object.freeze(o); Object.assign(o, {a: 2}); o.a"), 1.0);
    assert_eq!(eval("let o = {a: 1}; Object.freeze(o); Object.assign(o, {b: 3}); o.b").to_string(), "undefined");
    // Primitives count as frozen, as in JS.
    assert_eq!(eval("Object.isFrozen(1)").to_string(), "true");
}

#[test]
fn object_statics_copy_and_inspect() {
    assert_eq!(eval_num("Object.values({a: 1, b: 2})[1]"), 2.0);
    assert_eq!(eval_num("Object.values({a: 1}).length"), 1.0);
    assert_eq!(eval_num("Object.assign({a: 1}, {b: 2}, {c: 3}).c"), 3.0);
    // `assign` writes into its target and returns it.
    assert_eq!(eval_num("let t = {a: 1}; Object.assign(t, {a: 9}); t.a"), 9.0);
    assert_eq!(eval("let o = {a: 1}; Object.assign(o, {b: 2}) === o").to_string(), "true");
    // `create` sets the prototype, so an inherited property is readable.
    assert_eq!(eval_num("let o = Object.create({x: 5}); o.x"), 5.0);
    assert_eq!(eval("Object.create({x: 5}).hasOwnProperty('x')").to_string(), "false");
    assert_eq!(eval_num("Object.fromEntries([['a', 1], ['b', 2]]).b"), 2.0);
    // `freeze` is a no-op that returns the same object.
    assert_eq!(eval("let o = {a: 1}; Object.freeze(o) === o").to_string(), "true");
    assert_eq!(eval("({a: 1}).propertyIsEnumerable('a')").to_string(), "true");
    assert_eq!(eval("({a: 1}).propertyIsEnumerable('b')").to_string(), "false");
}

#[test]
fn string_code_point_at() {
    assert_eq!(eval_num("'A'.codePointAt(0)"), 65.0);
    assert_eq!(eval_num("'€'.codePointAt(0)"), 8364.0);
    assert_eq!(eval("'abc'.codePointAt(5)").to_string(), "undefined");
}

#[test]
fn atob_btoa_and_uri_codecs() {
    assert_eq!(eval("btoa('hi')").to_string(), "aGk=");
    assert_eq!(eval("atob('aGk=')").to_string(), "hi");
    assert_eq!(eval("encodeURIComponent('a b&c')").to_string(), "a%20b%26c");
    assert_eq!(eval("decodeURIComponent('%26')").to_string(), "&");
    assert_eq!(
        eval("decodeURI(encodeURI('a b?x=1&y=2'))").to_string(),
        "a b?x=1&y=2"
    );
}

#[test]
fn member_access_on_a_nullish_base_is_lenient() {
    // Deliberate deviation from JS, which throws a TypeError: a member access
    // on `null`/`undefined` yields `undefined`.
    assert_eq!(eval("let a = null; a.b").to_string(), "undefined");
    assert_eq!(eval("let a = undefined; a.b").to_string(), "undefined");
    assert_eq!(eval("let a = null; a.b.c").to_string(), "undefined");
    assert_eq!(eval("let a = null; a[0]").to_string(), "undefined");
}

#[test]
fn string_methods_and_from_char_code() {
    assert_eq!(eval("'abc'.startsWith('ab')").to_string(), "true");
    assert_eq!(eval("'abc'.startsWith('bc')").to_string(), "false");
    assert_eq!(eval("'  a  '.trimEnd()").to_string(), "  a");
    assert_eq!(eval("'abcdef'.substr(1, 3)").to_string(), "bcd");
    assert_eq!(eval("String.fromCharCode(65, 66)").to_string(), "AB");
}

#[test]
fn optional_chaining_short_circuits() {
    assert_eq!(eval_num("let o = {a: {b: 1}}; o?.a?.b"), 1.0);
    assert_eq!(eval("let n = null; n?.a").to_string(), "undefined");
    assert_eq!(eval("let n = undefined; n?.a").to_string(), "undefined");
    assert_eq!(eval("let n = null; n?.[0]").to_string(), "undefined");
    assert_eq!(eval_num("let a = [7]; a?.[0]"), 7.0);
    assert_eq!(eval("let o = {}; o.missing?.x").to_string(), "undefined");
    assert_eq!(eval("let f = null; f?.()").to_string(), "undefined");
    assert_eq!(eval_num("let o = {f: function (x) { return x + 1; }}; o.f?.(1)"), 2.0);
    // A short-circuited call does not evaluate its arguments.
    assert_eq!(eval_num("let n = 0; let o = null; o?.f(n = 1); n"), 0.0);
    // Links after the short circuit: `a?.b.c` is `undefined`, not a throw.
    assert_eq!(eval("let a = null; a?.b.c").to_string(), "undefined");
    assert_eq!(eval("let a = {}; a?.b.c").to_string(), "undefined");
}

#[test]
fn map_and_set_store_values() {
    // Map: set/get/has/delete, a live `size`, and chaining off `set`.
    assert_eq!(eval_num("let m = new Map(); m.set('a', 1); m.get('a')"), 1.0);
    assert_eq!(eval("let m = new Map(); m.set('a', 1); m.has('a')").to_string(), "true");
    assert_eq!(eval("let m = new Map(); m.set('a', 1); m.has('b')").to_string(), "false");
    assert_eq!(eval("let m = new Map(); m.set('a', 1); m.delete('a')").to_string(), "true");
    assert_eq!(eval("let m = new Map(); m.delete('a')").to_string(), "false");
    assert_eq!(eval_num("let m = new Map(); m.set('a', 1); m.delete('a'); m.size"), 0.0);
    assert_eq!(eval_num("let m = new Map([['a', 1], ['b', 2]]); m.size"), 2.0);
    assert_eq!(eval_num("let m = new Map(); m.set('a', 1).set('b', 2); m.size"), 2.0);
    assert_eq!(eval("let m = new Map([['a', 1]]); m.keys()[0]").to_string(), "a");
    assert_eq!(eval_num("let m = new Map([['a', 1], ['b', 2]]); m.values()[0]"), 1.0);
    assert_eq!(eval_num("let m = new Map([['a', 1]]); m.entries()[0][1]"), 1.0);
    // Set: dedupes, has/delete, a live `size`, and chaining off `add`.
    assert_eq!(eval_num("let s = new Set([1, 1, 2]); s.size"), 2.0);
    assert_eq!(eval("let s = new Set([1, 1, 2]); s.has(2)").to_string(), "true");
    assert_eq!(eval_num("let s = new Set(); s.add(1).add(2); s.size"), 2.0);
    assert_eq!(eval("let s = new Set([1]); s.delete(1)").to_string(), "true");
    assert_eq!(eval("let s = new Set([1]); s.delete(2)").to_string(), "false");
    assert_eq!(eval_num("let s = new Set([1, 2]); s.values()[1]"), 2.0);
}

#[test]
fn json_parse_reads_values() {
    assert_eq!(eval_num("JSON.parse('{\"a\":1}').a"), 1.0);
    assert_eq!(eval_num("JSON.parse('[1, 2, 3]')[1]"), 2.0);
    assert_eq!(eval_num("JSON.parse('[1, 2, 3]').length"), 3.0);
    assert_eq!(eval("JSON.parse('\"hi\"')").to_string(), "hi");
    assert_eq!(eval("JSON.parse('true')").to_string(), "true");
    assert_eq!(eval("JSON.parse('null')").to_string(), "null");
    // Whitespace and nesting around the value are skipped.
    assert_eq!(eval_num("JSON.parse(' { \"a\" : [0, {\"b\": 2}] } ').a[1].b"), 2.0);
    // A round trip through JSON.stringify.
    assert_eq!(eval_num("JSON.parse(JSON.stringify({a: [1, 2]})).a[1]"), 2.0);
}

#[test]
fn in_operator_checks_membership() {
    assert_eq!(eval("'a' in {a: 1}").to_string(), "true");
    assert_eq!(eval("'b' in {a: 1}").to_string(), "false");
    // A numeric key is converted to a property key, as in JS.
    assert_eq!(eval("1 in {1: 'x'}").to_string(), "true");
    assert_eq!(eval("2 in {1: 'x'}").to_string(), "false");
    // Array indices and `length`.
    assert_eq!(eval("0 in [10, 20]").to_string(), "true");
    assert_eq!(eval("2 in [10, 20]").to_string(), "false");
    assert_eq!(eval("'length' in [10]").to_string(), "true");
    // A non-object right operand is `false` here rather than a TypeError.
    assert_eq!(eval("'a' in 'abc'").to_string(), "false");
}

#[test]
fn array_is_array() {
    assert_eq!(eval("Array.isArray([1, 2])").to_string(), "true");
    assert_eq!(eval("Array.isArray([])").to_string(), "true");
    assert_eq!(eval("Array.isArray({})").to_string(), "false");
    assert_eq!(eval("Array.isArray('ab')").to_string(), "false");
    assert_eq!(eval("Array.isArray()").to_string(), "false");
    // An array-like is not an array.
    assert_eq!(eval("Array.isArray({length: 0})").to_string(), "false");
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
fn void_yields_undefined_and_still_evaluates_its_operand() {
    assert_eq!(eval("void 0").to_string(), "undefined");
    assert_eq!(eval("typeof void 0").to_string(), "undefined");
    // The operand is evaluated for its side effects, then discarded.
    assert_eq!(eval_num("var n = 0; void (n = 7); n"), 7.0);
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

