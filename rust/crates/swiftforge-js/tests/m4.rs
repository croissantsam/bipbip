//! M4 modern-JS tests: promises, async/await, arrows, templates, modules.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Context, Interpreter, Object, Value};

struct Ctx {
    logs: Rc<RefCell<Vec<String>>>,
    modules: Rc<RefCell<std::collections::HashMap<String, String>>>,
}

impl Context for Ctx {
    fn get_global(&self, name: &str) -> Option<Value> {
        if name == "console" {
            let logs = self.logs.clone();
            let obj = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
            obj.as_object().borrow_mut().set(
                "log",
                Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                    move |_i, _t, args| {
                        let parts: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                        logs.borrow_mut().push(parts.join(" "));
                        Ok(Value::Undefined)
                    },
                )))),
            );
            return Some(obj);
        }
        None
    }
    fn get_prop(&self, _o: &Value, _k: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _o: &Value, _k: &str, _v: Value) -> bool {
        false
    }
    fn call_method(&self, _t: &Value, _m: &str, _a: Vec<Value>) -> Option<swiftforge_js::Result<Value>> {
        None
    }
    fn get_module_source(&self, spec: &str) -> Option<String> {
        self.modules.borrow().get(spec).cloned()
    }
}

fn eval(src: &str) -> Value {
    let ctx = Ctx {
        logs: Rc::new(RefCell::new(Vec::new())),
        modules: Rc::new(RefCell::new(std::collections::HashMap::new())),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run")
}

#[test]
fn arrow_functions() {
    assert_eq!(eval("let f = (a, b) => a + b; f(2, 3)").to_number(), 5.0);
    assert_eq!(eval("let sq = x => x * x; sq(4)").to_number(), 16.0);
}

#[test]
fn url_and_urlsearchparams_basic() {
    assert_eq!(eval("let u = new URL('https://example.com:8080/a/b?x=1#h'); u.host").to_string(), "example.com:8080");
    assert_eq!(eval("let u = new URL('https://example.com/a'); u.pathname").to_string(), "/a");
    assert_eq!(eval("let u = new URL('https://example.com'); u.toString()").to_string(), "https://example.com/");
    let p = eval("let s = new URLSearchParams('a=1&b=2'); s.get('b')");
    assert_eq!(p.to_string(), "2");
    assert_eq!(eval("let s = new URLSearchParams('a=1'); s.toString()").to_string(), "a=1");
}

#[test]
fn function_constructor_basic() {
    assert_eq!(eval("Function(\"return 42\")()").to_number(), 42.0);
    assert_eq!(eval("Function(\"a\",\"b\",\"return a+b\")(1,2)").to_number(), 3.0);
    // Should not throw.
    let _ = eval("Function(\"return this\")()");
}

#[test]
fn template_literals() {
    assert_eq!(eval("let n = 5; `val=${n}`").to_string(), "val=5");
    assert_eq!(eval("`a${1+1}b`").to_string(), "a2b");
}

#[test]
fn promise_then_runs() {
    // Promise.resolve(10).then(x => x+1) -> final value via a captured var.
    let v = eval(
        "let out = 0; Promise.resolve(10).then(function(x){ out = x + 1; }); out",
    );
    assert_eq!(v.to_number(), 11.0);
}

#[test]
fn promise_chain_order() {
    // The trailing identifier is re-read after microtasks drain, so it observes
    // the final state set by the last .then.
    let v = eval(
        "let out = ''; \
         Promise.resolve(1).then(function(x){ return x+1; }) \
                           .then(function(x){ out = 'v' + x; }); \
         out",
    );
    assert_eq!(v.to_string(), "v2");
}

#[test]
fn new_promise_executor() {
    let v = eval(
        "let out = 0; \
         let p = new Promise(function(resolve){ resolve(42); }); \
         p.then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 42.0);
}

#[test]
fn async_function_returns_promise() {
    let v = eval(
        "async function f(){ return 7; } \
         let out = 0; f().then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 7.0);
}

#[test]
fn await_fulfilled() {
    let v = eval(
        "async function f(){ let x = await Promise.resolve(5); return x + 1; } \
         let out = 0; f().then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 6.0);
}

#[test]
fn promise_catch() {
    let v = eval(
        "let out = ''; \
         Promise.reject('err').catch(function(e){ out = e; }); out",
    );
    assert_eq!(v.to_string(), "err");
}

#[test]
fn es_module_import() {
    let ctx = Ctx {
        logs: Rc::new(RefCell::new(Vec::new())),
        modules: Rc::new(RefCell::new(std::collections::HashMap::from([(
            "math".to_string(),
            "export function add(a,b){ return a+b; } export const PI = 3;".to_string(),
        )]))),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse("import { add, PI } from 'math'; add(2, PI)").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 5.0);
}

#[test]
fn default_export_import() {
    let ctx = Ctx {
        logs: Rc::new(RefCell::new(Vec::new())),
        modules: Rc::new(RefCell::new(std::collections::HashMap::from([(
            "m".to_string(),
            "export default 99;".to_string(),
        )]))),
    };
    let mut interp = Interpreter::new(&ctx);
    let prog = swiftforge_js::parse("import m from 'm'; m").unwrap();
    let v = interp.run(&prog).unwrap();
    assert_eq!(v.to_number(), 99.0);
}

#[test]
fn math_builtins() {
    assert_eq!(eval("Math.floor(3.7)").to_number(), 3.0);
    assert_eq!(eval("Math.max(1, 5, 2)").to_number(), 5.0);
    assert!(eval("Math.PI").to_number() > 3.14);
}

#[test]
fn json_stringify_object() {
    let s = eval("JSON.stringify({a: 1, b: 'x'})").to_string();
    assert!(s.contains("\"a\":1"), "got {s}");
    assert!(s.contains("\"b\":\"x\""), "got {s}");
}

#[test]
fn object_keys_basic() {
    let v = eval("Object.keys({a: 1, b: 2}).length");
    assert_eq!(v.to_number(), 2.0);
}

#[test]
fn array_push_pop() {
    assert_eq!(eval("let a = [1]; a.push(2); a.length").to_number(), 2.0);
    assert_eq!(eval("let a = [1,2]; a.pop()").to_number(), 2.0);
}

// Object.entries
#[test]
fn object_entries() {
    let v = eval("Object.entries({a: 1, b: 2}).length");
    assert_eq!(v.to_number(), 2.0);
    // Check entries contain expected key-value pairs (order not guaranteed due to HashMap)
    let v = eval("Object.entries({b: 2, a: 1})");
    if let Value::Object(o) = &v {
        let o = o.borrow();
        assert_eq!(o.elements.len(), 2);
        let mut keys: Vec<String> = o.elements.iter().map(|e| {
            if let Value::Object(pair) = e {
                let p = pair.borrow();
                p.elements.first().cloned().unwrap_or(Value::Undefined).to_string()
            } else {
                String::new()
            }
        }).collect();
        keys.sort();
        assert_eq!(keys, vec!["a".to_string(), "b".to_string()]);
    } else {
        panic!("expected array");
    }
    let v = eval("Object.entries([10, 20])[1][1]");
    assert_eq!(v.to_number(), 20.0);
}

// Array.prototype.flat
#[test]
fn array_flat() {
    assert_eq!(eval("[1, [2, [3]]].flat().length").to_number(), 3.0);
    assert_eq!(eval("[1, [2, [3]]].flat(1)[1]").to_number(), 2.0);
    assert_eq!(eval("[1, [2, [3]]].flat(2)[2]").to_number(), 3.0);
}

// Array.prototype.fill
#[test]
fn array_fill() {
    let v = eval("let a = [1,2,3]; a.fill(0); a[1]");
    assert_eq!(v.to_number(), 0.0);
    let v = eval("let a = [1,2,3]; a.fill(5, 1); a[0]");
    assert_eq!(v.to_number(), 1.0);
    assert_eq!(eval("let a = [1,2,3]; a.fill(5, 1).length").to_number(), 3.0);
}

// Array.prototype.findIndex
#[test]
fn array_find_index() {
    assert_eq!(eval("[1,2,3].findIndex(x => x > 1)").to_number(), 1.0);
    assert_eq!(eval("[1,2,3].findIndex(x => x > 10)").to_number(), -1.0);
}

// String.prototype.padStart / padEnd
#[test]
fn string_pad() {
    assert_eq!(eval("'5'.padStart(2, '0')").to_string(), "05");
    assert_eq!(eval("'5'.padEnd(2, '0')").to_string(), "50");
}

// String.prototype.repeat
#[test]
fn string_repeat() {
    assert_eq!(eval("'ab'.repeat(3)").to_string(), "ababab");
    assert_eq!(eval("'x'.repeat(0)").to_string(), "");
}

// String.prototype.matchAll
#[test]
fn string_match_all() {
    let v = eval("'a1 b2 c3'.matchAll(/\\d/g).length");
    assert_eq!(v.to_number(), 3.0);
}

// Number.isInteger / isFinite / parseFloat / parseInt
#[test]
fn number_statics() {
    assert_eq!(eval("Number.isInteger(3)").to_string(), "true");
    assert_eq!(eval("Number.isInteger(3.5)").to_string(), "false");
    assert_eq!(eval("Number.isFinite(5)").to_string(), "true");
    assert_eq!(eval("Number.isFinite(Infinity)").to_string(), "false");
    assert_eq!(eval("Number.parseFloat('3.14')").to_number(), 3.14);
    assert_eq!(eval("Number.parseInt('0x10', 16)").to_number(), 16.0);
}

// Math additional methods
#[test]
fn math_more() {
    assert!((eval("Math.sin(0)").to_number() - 0.0).abs() < 1e-10);
    assert!((eval("Math.cos(0)").to_number() - 1.0).abs() < 1e-10);
    assert!((eval("Math.exp(1)").to_number() - 2.718281828).abs() < 1e-6);
    assert!((eval("Math.hypot(3, 4)").to_number() - 5.0).abs() < 1e-10);
    assert_eq!(eval("Math.clamp(5, 0, 10)").to_number(), 5.0);
    assert_eq!(eval("Math.clamp(15, 0, 10)").to_number(), 10.0);
}

// async / await inside a function body
#[test]
fn async_function_returns_a_promise_that_resolves_to_its_return() {
    let v = eval(
        "let out = ''; \
         async function f() { return 1; } \
         f().then(function(x){ out = 'got:' + x; }); out",
    );
    assert_eq!(v.to_string(), "got:1");
}

#[test]
fn await_inside_an_async_function_resumes_with_the_value() {
    let v = eval(
        "let out = ''; \
         async function f() { const x = await Promise.resolve(5); return x + 1; } \
         f().then(function(x){ out = x; }); out",
    );
    assert_eq!(v.to_number(), 6.0);
    // Awaiting a promise produced by `.then` still resumes the function.
    let w = eval(
        "let out = ''; \
         async function g() { \
             const x = await Promise.resolve(1).then(function(n){ return n + 4; }); \
             return x; \
         } \
         g().then(function(x){ out = x; }); out",
    );
    assert_eq!(w.to_number(), 5.0);
}

// Headers / Response
#[test]
fn headers_are_case_insensitive_and_response_carries_status_and_body() {
    // Names are case-insensitive; `set` replaces, `delete` removes.
    assert_eq!(
        eval("new Headers({'Content-Type': 'text/plain'}).get('content-type')").to_string(),
        "text/plain"
    );
    assert_eq!(
        eval("let h = new Headers(); h.set('X-A', '1'); h.has('x-a') + '|' + h.has('X-B')")
            .to_string(),
        "true|false"
    );
    assert_eq!(
        eval("let h = new Headers(); h.set('X-A', '1'); h.set('x-a', '2'); h.get('X-A')")
            .to_string(),
        "2"
    );
    assert_eq!(
        eval("let h = new Headers(); h.set('X-A', '1'); h.delete('x-a'); h.has('X-A')")
            .to_string(),
        "false"
    );
    // Response: status, ok, instanceof, and an async body.
    assert_eq!(
        eval("new Response('hi', {status: 201}).status").to_number(),
        201.0
    );
    assert_eq!(
        eval("let r = new Response('hi', {status: 201}); r.ok + '|' + (r instanceof Response)")
            .to_string(),
        "true|true"
    );
    assert_eq!(eval("new Response('hi', {status: 404}).ok").to_string(), "false");
    assert_eq!(
        eval("let out = ''; new Response('hi').text().then(function (t) { out = t; }); out")
            .to_string(),
        "hi"
    );
    assert_eq!(
        eval("let out = 0; new Response('{\"a\":7}').json().then(function (v) { out = v.a; }); out")
            .to_string(),
        "7"
    );
    assert_eq!(
        eval("new Response('hi', {headers: new Headers({'X-B': 'b'})}).headers.get('x-b')")
            .to_string(),
        "b"
    );
}

// Promise.all / Promise.race
#[test]
fn promise_all_keeps_order() {
    let v = eval(
        "let out = ''; \
         Promise.all([Promise.resolve(1), Promise.resolve(2)]).then(function(r){ \
             out = r[0] + ',' + r[1]; \
         }); out",
    );
    assert_eq!(v.to_string(), "1,2");
}

#[test]
fn promise_race_takes_the_first_settled() {
    let v = eval(
        "let out = ''; \
         Promise.race([Promise.resolve('fast'), Promise.resolve('slow')]).then(function(r){ \
             out = r; \
         }); out",
    );
    assert_eq!(v.to_string(), "fast");
}

// Promise.allSettled
#[test]
fn promise_all_settled() {
    let v = eval(
        "let out = ''; \
         Promise.allSettled([Promise.resolve(1), Promise.reject('x')]).then(function(r){ \
             out = r[0].status + r[1].status; \
         }); out",
    );
    assert_eq!(v.to_string(), "fulfilledrejected");
}

// Promise.any
#[test]
fn promise_any() {
    let v = eval(
        "let out = ''; \
         Promise.any([Promise.reject('a'), Promise.resolve(1)]).then(function(r){ \
             out = 'ok:' + r; \
         }); out",
    );
    assert_eq!(v.to_string(), "ok:1");
}

// queueMicrotask
#[test]
fn queue_microtask() {
    let v = eval(
        "let out = ''; \
         queueMicrotask(function(){ out = 'mq'; }); \
         out",
    );
    assert_eq!(v.to_string(), "mq");
}

// TextEncoder
#[test]
fn text_encoder() {
    assert_eq!(eval("typeof TextEncoder").to_string(), "function");
    let v = eval("new TextEncoder().encode('ab')");
    if let Value::Object(o) = &v {
        let o = o.borrow();
        assert_eq!(o.elements.len(), 2);
    } else {
        panic!("expected array, got {:?}", v);
    }
}

// crypto.randomUUID
#[test]
fn crypto_random_uuid() {
    let v = eval("crypto.randomUUID()");
    let s = v.to_string();
    assert!(s.len() == 36, "UUID should be 36 chars, got {s}");
    assert!(s.contains('-'), "UUID should contain dashes");
}

// structuredClone
#[test]
fn structured_clone() {
    let v = eval("structuredClone({a: 1, b: [2, 3]}).a");
    assert_eq!(v.to_number(), 1.0);
    let v = eval("structuredClone([1, 2, 3])[1]");
    assert_eq!(v.to_number(), 2.0);
    let v = eval("structuredClone(42)");
    assert_eq!(v.to_number(), 42.0);
}



#[test]
fn hasown_and_at_basic() {
    assert_eq!(eval("Object.hasOwn({a:1}, 'a')").to_string(), "true");
    assert_eq!(eval("Object.hasOwn({a:1}, 'b')").to_string(), "false");
    assert_eq!(eval("[10,20,30].at(-1)").to_number(), 30.0);
    assert_eq!(eval("'abc'.at(-1)").to_string(), "c");
}

#[test]
fn findlast_basic() {
    assert_eq!(eval("[1,2,3].findLast(x => x > 1)").to_number(), 3.0);
    assert_eq!(eval("[1,2,3].findLastIndex(x => x > 1)").to_number(), 2.0);
}

#[test]
fn object_groupby_basic() {
    // Groups are arrays keyed by the callback's result.
    assert_eq!(
        eval("Object.groupBy([1,2,3,4], function (x) { return x % 2 === 0 ? 'even' : 'odd'; }).even.join(',')")
            .to_string(),
        "2,4"
    );
    assert_eq!(
        eval("Object.groupBy([1,2,3,4], function (x) { return x % 2 === 0 ? 'even' : 'odd'; }).odd.join(',')")
            .to_string(),
        "1,3"
    );
    // The callback receives the value and its index.
    assert_eq!(
        eval("Object.groupBy(['a','b'], function (x, i) { return i; })[1].join(',')").to_string(),
        "b"
    );
}

#[test]
fn tosorted_basic() {
    assert_eq!(eval("[3,1,2].toReversed().join(',')").to_string(), "2,1,3");
    assert_eq!(eval("[1,2,3].with(1, 9).join(',')").to_string(), "1,9,3");
    assert_eq!(eval("[3,1,2].toSorted().join(',')").to_string(), "1,2,3");
}

#[test]
fn str_match_basic() {
    assert_eq!(eval("'abc123'.match('[0-9]+')").to_string(), "123");
}

#[test]
fn urlsearchparams_keys_values_entries() {
    assert_eq!(
        eval("new URLSearchParams('a=1&b=2').keys().join(',')").to_string(),
        "a,b"
    );
    assert_eq!(
        eval("new URLSearchParams('a=1&b=2').values().join(',')").to_string(),
        "1,2"
    );
    assert_eq!(
        eval("new URLSearchParams('a=1&b=2').entries().map(p => p.join('=')).join(';')").to_string(),
        "a=1;b=2"
    );
    // `Array.from(sp.keys())` — the shape used by Speedometer's params.mjs.
    assert_eq!(
        eval("Array.from(new URLSearchParams('x=1&y=2').keys()).join(',')").to_string(),
        "x,y"
    );
}

#[test]
fn urlsearchparams_accepts_a_record() {
    assert_eq!(
        eval("new URLSearchParams({a: 1, b: 'two'}).toString()").to_string(),
        "a=1&b=two"
    );
}

#[test]
fn urlsearchparams_append_set_delete_and_for_each() {
    assert_eq!(
        eval("var s = new URLSearchParams('a=1'); s.append('b', '2'); s.append('b', '3'); s.toString()")
            .to_string(),
        "a=1&b=2&b=3"
    );
    assert_eq!(
        eval("var s = new URLSearchParams('a=1&b=2'); s.set('a', '9'); s.toString()").to_string(),
        "a=9&b=2"
    );
    assert_eq!(
        eval("var s = new URLSearchParams('a=1&b=2'); s.delete('a'); s.toString()").to_string(),
        "b=2"
    );
    assert_eq!(
        eval("var s = new URLSearchParams('b=2&a=1'); s.sort(); s.toString()").to_string(),
        "a=1&b=2"
    );
    assert_eq!(
        eval("var s = new URLSearchParams('a=1&b=2'); var out = ''; s.forEach(function(v, k){ out += k + v; }); out")
            .to_string(),
        "a1b2"
    );
}

#[test]
fn object_property_order_is_insertion_order() {
    // Property enumeration must be deterministic and follow insertion order
    // (integer-like keys aside). This guards the Object `order` field.
    assert_eq!(
        eval("var o = {}; o.b = 1; o.a = 2; o.c = 3; Object.keys(o).join(',')").to_string(),
        "b,a,c"
    );
    assert_eq!(
        eval("var o = {z: 1, a: 2, m: 3}; Object.keys(o).join(',')").to_string(),
        "z,a,m"
    );
    // for..in follows the same order.
    assert_eq!(
        eval("var o = {z: 1, a: 2, m: 3}; var s = ''; for (var k in o) { s += k; } s").to_string(),
        "zam"
    );
    // JSON.stringify preserves order too.
    assert_eq!(
        eval("JSON.stringify({z: 1, a: 2})").to_string(),
        "{\"z\":1,\"a\":2}"
    );
    // Re-assigning an existing key keeps its original position.
    assert_eq!(
        eval("var o = {a: 1, b: 2}; o.a = 9; Object.keys(o).join(',')").to_string(),
        "a,b"
    );
    // delete then re-add moves the key to the end.
    assert_eq!(
        eval("var o = {a: 1, b: 2}; delete o.a; o.a = 3; Object.keys(o).join(',')").to_string(),
        "b,a"
    );
}

#[test]
fn keywords_are_valid_property_names() {
    // Any keyword may be used as an object-literal key / property name.
    let keys = [
        "interface", "instanceof", "in", "type", "const", "default", "class", "new",
        "delete", "typeof", "void", "this", "null", "true", "false", "yield", "await",
        "async", "from", "get", "set", "do", "switch", "case", "throw", "return",
        "function", "if", "else", "while", "for", "break", "continue", "var", "let",
        "import", "export", "undefined",
    ];
    for k in keys {
        let src = format!("var o = {{ {k}: 1 }}; o.{k}");
        let v = eval(&src);
        assert_eq!(v.to_number(), 1.0, "key {k} failed for {src}");
    }
    // `from` is also usable as a parameter name and a plain identifier.
    assert_eq!(eval("(function(from){ return from; })(7)").to_number(), 7.0);
    assert_eq!(eval("var from = 3; from").to_number(), 3.0);
    // Shorthand and method forms.
    assert_eq!(eval("var o = { do() { return 5; } }; o.do()").to_number(), 5.0);
}

#[test]
fn new_target_and_computed_destructuring_parse() {
    // `new.target` is a meta-property; it must parse and evaluate to undefined
    // outside a constructor (and member access on it yields undefined).
    assert_eq!(eval("var x = new.target; x === undefined").to_string(), "true");
    assert_eq!(eval("new.target.datasetElementType === undefined").to_string(), "true");
    // Computed keys in object destructuring declarations.
    assert_eq!(
        eval("var k = 'a'; var { [k]: v } = { a: 5 }; v").to_number(),
        5.0
    );
    // `from` as a named function expression.
    assert_eq!(eval("(function from(x){ return x + 1; })(41)").to_number(), 42.0);
}

#[test]
fn static_class_members_are_attached_to_the_constructor() {
    assert_eq!(
        eval("class A { static define(){ return 1; } } A.define()").to_number(),
        1.0
    );
    assert_eq!(
        eval("class A { static x = 5; } A.x").to_number(),
        5.0
    );
    // Static members exist before any instance is created.
    assert_eq!(
        eval("class A { static f(){ return 7; } } typeof A.f").to_string(),
        "function"
    );
    // Instance methods stay on the prototype, not the constructor.
    assert_eq!(
        eval("class A { m(){ return 1; } static m(){ return 2; } } A.m() + new A().m()").to_number(),
        3.0
    );
}

#[test]
fn regexp_exec_and_test() {
    assert_eq!(eval("var r = /Chrome\\/(\\d+)/; r.exec('Chrome/120') !== null").to_string(), "true");
    assert_eq!(eval("var r = /Chrome\\/(\\d+)/; r.exec('Chrome/120')[0]").to_string(), "Chrome/120");
    assert_eq!(eval("var r = /Chrome\\/(\\d+)/; r.exec('Chrome/120').index").to_number(), 0.0);
    assert_eq!(eval("var r = /Chrome\\/(\\d+)/; r.test('Chrome/120')").to_string(), "true");
    assert_eq!(eval("var r = /Chrome\\/(\\d+)/; r.test('nope')").to_string(), "false");
    assert_eq!(eval("var r = /\\d+/; r.exec('abc')").to_string(), "null");
}

#[test]
fn string_char_code_at() {
    assert_eq!(eval("'A'.charCodeAt(0)").to_number(), 65.0);
    assert_eq!(eval("'ABC'.charCodeAt(1)").to_number(), 66.0);
    assert!(eval("'A'.charCodeAt(5)").to_number().is_nan());
}

#[test]
fn destructuring_assignment_expression() {
    // Object destructuring assignment to existing bindings.
    assert_eq!(
        eval("var a, b; ({ a, b } = { a: 1, b: 2 }); a + b").to_number(),
        3.0
    );
    // Rename and default (default applies when the source is undefined).
    assert_eq!(
        eval("var x, y; ({ a: x, b: y = 9 } = { a: 5 }); x + y").to_number(),
        14.0
    );
    // Nested pattern.
    assert_eq!(
        eval("var p, w; ({ options: { p, w } } = { options: { p: 3, w: 4 } }); p * w").to_number(),
        12.0
    );
    // Array destructuring assignment.
    assert_eq!(
        eval("var m, n; [m, n] = [7, 8]; m + n").to_number(),
        15.0
    );
    // The expression's value is the right-hand side.
    assert_eq!(
        eval("var a; var r = ({ a } = { a: 42 }); r.a").to_number(),
        42.0
    );
}

#[test]
fn function_to_string_and_object_proto_methods() {
    // Function.prototype.toString exists (native functions).
    assert_eq!(eval("typeof (function(){}).toString").to_string(), "function");
    assert_eq!(eval("(function(){}).toString()").to_string(), "function () { [native code] }");
    // Plain objects inherit Object.prototype methods.
    assert_eq!(eval("({}).hasOwnProperty('x')").to_string(), "false");
    assert_eq!(eval("var o = {x: 1}; o.hasOwnProperty('x')").to_string(), "true");
    assert_eq!(eval("({}).toString()").to_string(), "[object Object]");
}

#[test]
fn date_statics_and_string_concat() {
    // Date is a function with static methods.
    assert_eq!(eval("typeof Date").to_string(), "function");
    assert_eq!(eval("typeof Date.now").to_string(), "function");
    assert!(eval("Date.now() > 0").to_string() == "true");
    assert_eq!(eval("typeof Date.parse").to_string(), "function");
    assert_eq!(eval("typeof Date.UTC").to_string(), "function");
    // String.prototype.concat.
    assert_eq!(eval("'a'.concat('b', 'c')").to_string(), "abc");
    assert_eq!(eval("'x'.concat(1, 2)").to_string(), "x12");
}

#[test]
fn array_shift_and_unshift() {
    assert_eq!(eval("var a = [1,2,3]; a.shift(); a.join(',')").to_string(), "2,3");
    assert_eq!(eval("var a = [1,2,3]; a.shift()").to_number(), 1.0);
    assert_eq!(eval("var a = []; a.shift() === undefined").to_string(), "true");
    assert_eq!(eval("var a = [2,3]; a.unshift(1); a.join(',')").to_string(), "1,2,3");
}
