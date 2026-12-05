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
fn a_native_write_invalidates_the_cached_member_read() {
    // Regression: the single-entry inline cache was only dropped by a
    // `set_member` write, so a host-side write (here `Object.defineProperty`,
    // which writes through `Object::set`) left a stale value cached.
    // `dp` is bound first so the call itself reads no member (a member read
    // would evict the single-entry cache and hide the bug).
    assert_eq!(
        eval("let o = {a: 1}; let dp = Object.defineProperty; function read(){ return o.a; } read(); dp(o, 'a', {value: 2}); read()")
            .to_number(),
        2.0
    );
}

#[test]
fn extends_inherits_methods_and_super_calls_the_parent() {
    let src = "class A { constructor(n){ this.n = n; } hi(){ return 'a' + this.n; } } \
               class B extends A { constructor(){ super(1); } hi(){ return 'b' + super.hi(); } } \
               class C extends A {} \
               let b = new B(); \
               b.hi() + '|' + b.n + '|' + (b instanceof A) + '|' + (b instanceof B) + '|' + new C(5).n";
    assert_eq!(
        eval(src).to_string(),
        "ba1|1|true|true|5",
        "a derived class inherits the parent's methods (via the prototype chain), `super(...)` runs the parent constructor on the instance, `super.hi()` runs the parent's method with the derived instance as `this`, and the implicit constructor forwards its arguments"
    );
}

#[test]
fn computed_object_keys() {
    assert_eq!(eval_num("let k = 'a'; let o = {[k]: 1}; o.a"), 1.0);
    // The key expression is evaluated, not taken literally.
    assert_eq!(eval_num("({[1 + 1]: 5})[2]"), 5.0);
    // A computed key mixes with plain ones.
    assert_eq!(eval_num("let k = 'x'; ({[k]: 1, y: 2}).y"), 2.0);
}

#[test]
fn default_parameters_apply_when_the_argument_is_missing() {
    assert_eq!(eval_num("function f(a, b = 2) { return a + b; } f(1)"), 3.0);
    assert_eq!(eval_num("function f(a, b = 2) { return a + b; } f(1, 10)"), 11.0);
    assert_eq!(eval_num("function f(a = 5) { return a; } f()"), 5.0);
    // `undefined` triggers the default; another falsy value does not.
    assert_eq!(eval_num("function f(a = 5) { return a; } f(undefined)"), 5.0);
    assert_eq!(eval_num("function f(a = 5) { return a; } f(0)"), 0.0);
}

#[test]
fn spread_and_rest() {
    // Spread into a call.
    assert_eq!(eval_num("function f(a, b, c) { return a + b + c; } f(...[1, 2, 3])"), 6.0);
    // Spread into an array literal.
    assert_eq!(eval("let a = [1, 2]; [0, ...a, 3].join(',')").to_string(), "0,1,2,3");
    // Rest parameter collects what is left.
    assert_eq!(eval_num("function f(...xs) { return xs.length; } f(1, 2, 3)"), 3.0);
    assert_eq!(eval_num("function f(a, ...rest) { return rest[0]; } f(1, 2, 3)"), 2.0);
    // Object spread copies own properties.
    assert_eq!(eval_num("let o = {a: 1}; ({...o, b: 2}).a"), 1.0);
}

#[test]
fn arrows_keep_the_enclosing_this() {
    // An arrow has no `this` of its own: it sees the enclosing function's.
    assert_eq!(eval_num("let o = {x: 1, f: function () { let g = () => this.x; return g(); }}; o.f()"), 1.0);
    // A function expression gets its `this` from its call site instead.
    assert_eq!(
        eval("let o = {x: 1, f: function () { let g = function () { return this.x; }; return g(); }}; o.f()")
            .to_string(),
        "undefined"
    );
}

#[test]
fn object_define_property_defines_values_and_accessors() {
    assert_eq!(eval_num("let o = {}; Object.defineProperty(o, 'x', {value: 1}); o.x"), 1.0);
    assert_eq!(eval_num("let o = {}; Object.defineProperty(o, 'x', {get: function () { return 7; }}); o.x"), 7.0);
    // An accessor runs on every read.
    assert_eq!(eval_num("let n = 0; let o = {}; Object.defineProperty(o, 'x', {get: function () { n = n + 1; return n; }}); o.x + o.x"), 3.0);
    // Deviation: a defined data property is enumerable, where JS defaults to
    // `enumerable: false`.
    assert_eq!(eval("let o = {}; Object.defineProperty(o, 'x', {value: 1}); Object.keys(o).join(',')").to_string(), "x");
}

#[test]
fn tagged_templates_call_the_tag_once() {
    assert_eq!(eval("function tag(s) { return s; } tag`hi`").to_string(), "hi");
    assert_eq!(eval("function tag(s) { return typeof s; } tag`hi`").to_string(), "string");
    assert_eq!(eval("function tag(s) { return s; } tag`a${1}b`").to_string(), "a1b");
}

#[test]
fn switch_takes_the_matching_case() {
    assert_eq!(eval_num("let x = 0; switch (2) { case 1: x = 1; break; case 2: x = 2; break; default: x = 3; } x"), 2.0);
    assert_eq!(eval_num("let x = 0; switch (9) { case 1: x = 1; break; default: x = 3; } x"), 3.0);
    // No `break` means fallthrough, as in JS.
    assert_eq!(eval_num("let x = 0; switch (1) { case 1: x = 1; case 2: x = x + 10; } x"), 11.0);
}

#[test]
fn instanceof_walks_the_prototype_chain() {
    assert_eq!(eval("function A() {}; let a = new A(); a instanceof A").to_string(), "true");
    assert_eq!(eval("function A() {}; let a = new A(); a instanceof function () {}").to_string(), "false");
    assert_eq!(eval("function A() {}; let b = {}; b instanceof A").to_string(), "false");
    // A primitive is never an instance.
    assert_eq!(eval("function A() {}; 1 instanceof A").to_string(), "false");
}

#[test]
fn symbol_values_and_registry() {
    assert_eq!(eval("typeof Symbol('x')").to_string(), "symbol");
    assert_eq!(eval("Symbol('x').toString()").to_string(), "Symbol(x)");
    // Each `Symbol()` call makes a distinct value.
    assert_eq!(eval("Symbol('a') === Symbol('a')").to_string(), "false");
    // `Symbol.for` is a registry: one symbol per key, and `keyFor` reads it back.
    assert_eq!(eval("Symbol.for('k') === Symbol.for('k')").to_string(), "true");
    assert_eq!(eval("Symbol.keyFor(Symbol.for('k'))").to_string(), "k");
    assert_eq!(eval("Symbol.keyFor(Symbol('k'))").to_string(), "undefined");
    // A symbol-keyed property is not enumerated by `Object.keys`.
    assert_eq!(eval_num("let o = {}; o[Symbol('s')] = 1; Object.keys(o).length"), 0.0);
}

#[test]
fn text_decoder_decodes_utf8_bytes() {
    assert_eq!(eval("new TextDecoder().decode(new Uint8Array([104, 105]))").to_string(), "hi");
    // A multi-byte character survives an encoder/decoder round trip.
    assert_eq!(eval("let b = new TextEncoder().encode('é'); new TextDecoder().decode(b)").to_string(), "é");
    assert_eq!(eval("new TextDecoder().decode(new Uint8Array([]))").to_string(), "");
}

#[test]
fn request_idle_callback_runs_immediately() {
    // A stub: no idle scheduling, the callback runs synchronously with no
    // `IdleDeadline` argument.
    assert_eq!(eval_num("let n = 0; requestIdleCallback(function () { n = n + 1; }); n"), 1.0);
}

#[test]
fn object_get_own_property_names() {
    assert_eq!(eval_num("Object.getOwnPropertyNames({a: 1, b: 2}).length"), 2.0);
    // Insertion order, own names only.
    assert_eq!(eval("Object.getOwnPropertyNames({a: 1, b: 2}).join(',')").to_string(), "a,b");
    assert_eq!(eval_num("Object.getOwnPropertyNames({}).length"), 0.0);
    // For an array it reports the indices only — no `length`, unlike JS.
    assert_eq!(eval("Object.getOwnPropertyNames([1, 2]).join(',')").to_string(), "0,1");
}

#[test]
fn array_iteration_and_transformation_methods() {
    assert_eq!(
        eval("let a = [1, 2, 3]; a.map(function (x) { return x * 2; }).join(',')").to_string(),
        "2,4,6"
    );
    assert_eq!(eval_num("let a = [1, 2, 3, 4]; a.filter(function (x) { return x % 2 === 0; }).length"), 2.0);
    assert_eq!(eval_num("let a = [1, 2, 3]; a.reduce(function (acc, x) { return acc + x; }, 0)"), 6.0);
    assert_eq!(eval_num("let n = 0; [1, 2, 3].forEach(function (x) { n = n + x; }); n"), 6.0);
    assert_eq!(eval("[1, 2, 3].some(function (x) { return x > 2; })").to_string(), "true");
    assert_eq!(eval("[1, 2, 3].every(function (x) { return x > 0; })").to_string(), "true");
    assert_eq!(eval("[1, 2, 3].every(function (x) { return x > 1; })").to_string(), "false");
    assert_eq!(eval("[3, 1, 2].sort().join(',')").to_string(), "1,2,3");
    assert_eq!(eval_num("[3, 1, 2].sort(function (a, b) { return b - a; })[0]"), 3.0);
    assert_eq!(eval_num("[1, 2, 3].slice(1)[0]"), 2.0);
    assert_eq!(eval_num("[1, 2, 3].slice(1).length"), 2.0);
    assert_eq!(eval("['a', 'b'].join('-')").to_string(), "a-b");
    assert_eq!(eval_num("let a = [1, 2, 3]; a.splice(1, 1); a.length"), 2.0);
    assert_eq!(eval_num("let a = [1, 2, 3]; a.splice(1, 1); a[1]"), 3.0);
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

#[test]
fn private_fields_initialize_per_instance_and_are_reachable_inside_the_class() {
    let src = "class Counter { \
        #count = 42; \
        #step = 2; \
        #bump(n){ this.#count = this.#count + n * this.#step; } \
        add(n){ this.#bump(n); return this; } \
        get value(){ return this.#count; } \
        static #instances = 0; \
        static made(){ Counter.#instances = Counter.#instances + 1; return Counter.#instances; } \
      } \
      let a = new Counter(); \
      let b = new Counter(); \
      a.add(4); \
      a.value + '|' + b.value + '|' + Counter.made() + '|' + Counter.made()";
    assert_eq!(
        eval(src).to_string(),
        "50|42|1|2",
        "`#count = 42` runs per instance (a and b start independent), a private method reads and writes the private field (`42 + 4*2 = 50`), the getter reads it back, and a static private field is only reachable through the class (`Counter.#instances` counts 1 then 2)"
    );
}

#[test]
fn static_blocks_run_at_definition_time_with_the_class_as_this() {
    let src = "class A { \
        static n = 1; \
        static { let local = 10; this.n = this.n + local; } \
        static #p = 2; \
        static { A.#p = A.#p * 5; } \
        static readP(){ return A.#p; } \
        static { let local = 'again'; A.tag = local; } \
      } \
      A.n + '|' + A.readP() + '|' + A.tag + '|' + typeof local";
    assert_eq!(
        eval(src).to_string(),
        "11|10|again|undefined",
        "each block sees the class as `this` (`1 + 10`), runs after the static fields (`#p * 5`), and keeps its own scope (`let local` twice, invisible outside the class)"
    );
}

#[test]
fn a_static_getter_on_a_class_reads_through_the_function_accessor() {
    let src = "class A { static #n = 2; static get p(){ return A.#n * 3; } } \
               function F(){} \
               Object.defineProperty(F, 'x', {get: function(){ return 7; }}); \
               let first = A.p; \
               F.x = 9; \
               first + '|' + A.p + '|' + F.x + '|' + (typeof A.p)";
    assert_eq!(
        eval(src).to_string(),
        "6|6|7|number",
        "a class static getter desugars to an accessor on the class function, so member reads on the function go through it (`A.p` is `2*3`), the accessor is reachable twice with the same value, and a plain write to a getter-only key does not shadow the accessor"
    );
}

#[test]
fn destructuring_rest_collects_the_remaining_keys_elements_and_arguments() {
    let src = "let {a, ...rest} = {a: 1, b: 2, c: 3}; \
               let [x, ...more] = [1, 2, 3]; \
               function f(p, ...args){ return args.length; } \
               let proto = {inh: 'x'}; \
               let src = Object.create(proto); \
               src.a = 1; src.b = 2; \
               let {a: owned, ...fromSrc} = src; \
               a + '|' + rest.b + rest.c + '|' + ('a' in rest) + '|' + x + '|' + more.length + '|' + f(0, 1, 2) \
                 + '|' + fromSrc.b + '|' + ('inh' in src) + '|' + ('inh' in fromSrc) + '|' + (fromSrc.inh === undefined) + '|' + owned";
    assert_eq!(
        eval(src).to_string(),
        "1|23|false|1|2|2|2|true|false|true|1",
        "object rest keeps the other keys (`b`, `c`) but excludes the destructured one (`a` is not in rest) and only copies own keys (a source created with `Object.create(proto)` has `inh` on its chain: `'inh' in src` is true, `'inh' in fromSrc` and `fromSrc.inh` are not), array rest slices from its position, and a rest parameter collects the extra arguments"
    );
}

/// A context that also serves ES module sources, for `import(...)`.
struct ModuleCtx {
    modules: std::collections::HashMap<String, String>,
}

impl Context for ModuleCtx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _o: &Value, _k: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _o: &Value, _k: &str, _v: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _t: &Value,
        _m: &str,
        _a: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
    fn get_module_source(&self, spec: &str) -> Option<String> {
        self.modules.get(spec).cloned()
    }
}

fn eval_with_modules(src: &str, modules: &[(&str, &str)]) -> Value {
    let ctx = ModuleCtx {
        modules: modules
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

#[test]
fn regexp_groups_lookaround_and_replace_callback() {
    let v = eval(
        "var m = /(\\d{4})-(\\d{2})/.exec('on 2023-12!'); \
         var s1 = m[0] + '/' + m[1] + '/' + m[2] + '@' + m.index; \
         var s2 = (/(a)(b)?/.exec('a')[2] === undefined) + '|' \
                  + /(a(b)c)/.exec('abc')[1] + '/' + /(a(b)c)/.exec('abc')[2]; \
         var s3 = 'ac ab'.replace(/a(?!b)/g, 'X') + '|' + 'ab'.replace(/a(?=b)/g, 'X'); \
         var s4 = '$5 and $10'.replace(/(?<=\\$)\\d+/g, 'N') + '|' \
                  + 'a1b1'.replace(/(?<!a)\\d/g, 'X'); \
         var s5 = 'x 2023-12'.replace(/(\\d{4})-(\\d{2})/, function(m, y, mo, off, str){ \
             return y + '/' + mo + '@' + off + '|' + (str === 'x 2023-12'); }); \
         var s6 = '2023-12'.replace(/(\\d{4})-(\\d{2})/, '$2/$1') + '|' \
                  + '2023-12'.replace(/\\d+/, '[$&]') + '|' \
                  + 'ab'.replace(/a/, '$$'); \
         var s7 = 'a'.replace(/(a)(b)?/, function(m, g1, g2){ \
             return g1 + '|' + (g2 === undefined); }); \
         var s8 = /(?<y>\\d{4})/.exec('2023').groups.y + '|' + /(a)/.exec('a').groups; \
         var summary = s1 + ' ' + s2 + ' ' + s3 + ' ' + s4 + ' ' + s5 + ' ' + s6 \
                       + ' ' + s7 + ' ' + s8; \
         summary",
    );
    assert_eq!(
        v.to_string(),
        "2023-12/2023/12@3 true|abc/b Xc ab|Xb $N and $N|a1bX \
         x 2023/12@2|true 12/2023|[2023]-12|$b a|true 2023|undefined"
    );
}

#[test]
fn date_instances_expose_getters_and_iso_strings() {
    let v = eval(
        "var d = new Date(Date.UTC(2023, 11, 25, 12, 34, 56, 789)); \
         [d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate(), d.getUTCDay(), \
          d.getUTCHours(), d.getUTCMinutes(), d.getUTCSeconds(), \
          d.getUTCMilliseconds()].join(',') \
           + '|' + d.toISOString() \
           + '|' + (new Date('2023-12-25T12:34:56.789Z').getTime() === d.getTime()) \
           + '|' + d.toUTCString() \
           + '|' + typeof new Date(0).getFullYear() \
           + '|' + new Date(Number.NaN).toISOString()",
    );
    assert_eq!(
        v.to_string(),
        "2023,11,25,1,12,34,56,789|2023-12-25T12:34:56.789Z|true|\
         Mon, 25 Dec 2023 12:34:56 GMT|number|Invalid Date"
    );
}

#[test]
fn dynamic_import_resolves_the_module_namespace() {
    let v = eval_with_modules(
        // `run` drains microtasks only after the last statement and then
        // re-reads a trailing *pure* expression, so the summary is assembled in
        // a final `then` and read back through the `summary` identifier.
        // `import.meta.url` starts the statement, which is the parser path
        // that used to be mistaken for an import declaration.
        "import.meta.url; \
         var ns = null, failed = null, summary = 'pending'; \
         import('dyn').then(function(m){ ns = m.twice(m.n) + '|' + typeof m.twice + '|' + m.url; }); \
         import('nope').catch(function(e){ failed = String(e); }) \
           .then(function(){ summary = ns + '|' + failed; }); \
         summary",
        &[(
            "dyn",
            "export const n = 7; export function twice(x){ return x * 2; } \
             export const url = import.meta.url;",
        )],
    );
    assert_eq!(v.to_string(), "14|function|dyn|TypeError: module not found: nope");
}

