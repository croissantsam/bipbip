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
    // A tag gets the string parts as an array, with its own `raw` array, and
    // the substitutions as later arguments, as the spec says.
    assert_eq!(eval("function tag(s) { return s.join('|'); } tag`hi`").to_string(), "hi");
    assert_eq!(eval("function tag(s) { return Array.isArray(s); } tag`hi`").to_string(), "true");
    assert_eq!(
        eval("function tag(s) { return s.hasOwnProperty('raw') && s.raw[0]; } tag`hi`").to_string(),
        "hi"
    );
    assert_eq!(
        eval("function tag(s, a, b) { return s.join('|') + '/' + a + b; } tag`x${1}y${2}z`")
            .to_string(),
        "x|y|z/12"
    );
    // A chunk at the start or the end that holds no text is still a chunk: the
    // strings array always has one more entry than there are values. lit-html
    // reads `strings.length - 1` to know how many parts a template has, and a
    // dropped empty chunk moves every marker to the wrong place.
    assert_eq!(
        eval("function tag(s) { return s.length + ':' + s.join('|'); } tag`${1}<ul></ul>${2}`")
            .to_string(),
        "3:|<ul></ul>|"
    );
    assert_eq!(
        eval("function tag(s) { return s.raw.length + ':' + s.raw.join('|'); } tag`${1}a`")
            .to_string(),
        "2:|a"
    );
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
fn string_length_counts_utf16_units() {
    // `length` counts UTF-16 code units as in JS: a character outside the BMP
    // (a surrogate pair) is two of them, an accented Latin one is one.
    assert_eq!(eval_num("'abc'.length"), 3.0);
    assert_eq!(eval_num("''.length"), 0.0);
    assert_eq!(eval_num("'é'.length"), 1.0);
    assert_eq!(eval_num("'😀'.length"), 2.0);
    assert_eq!(eval_num("'a😀b'.length"), 4.0);
}

#[test]
fn the_engine_provides_the_regexp_global() {
    // It used to exist only in the host (webapi installed its own, whose
    // `test` ignored flags); the engine now owns it, so a bare interpreter has
    // a working constructor just like it has `/literal/`.
    assert_eq!(eval("typeof RegExp").to_string(), "function");
    assert_eq!(eval("new RegExp('b').test('abc')").to_string(), "true");
    assert_eq!(eval("new RegExp('b').test('xyz')").to_string(), "false");
    assert_eq!(eval("new RegExp('b', 'i').test('ABC')").to_string(), "true");
    assert_eq!(eval("new RegExp('b').source").to_string(), "b");
    assert_eq!(eval("new RegExp('a', 'gi').flags").to_string(), "gi");
    assert_eq!(eval("new RegExp('a', 'gi').toString()").to_string(), "/a/gi");
    assert_eq!(eval("new RegExp().source").to_string(), "");
    assert_eq!(eval("new RegExp(undefined).source").to_string(), "");
    // `RegExp(re)` hands the same object back; `RegExp(re, flags)` keeps its
    // source and takes the new flags.
    assert_eq!(eval("var r = /x/g; RegExp(r) === r").to_string(), "true");
    assert_eq!(eval("new RegExp(/x/, 'i').toString()").to_string(), "/x/i");
    // And it is interchangeable with a literal everywhere.
    assert_eq!(
        eval("'a😀b'.replace(new RegExp('b'), 'X')").to_string(),
        "a😀X"
    );
    assert_eq!(eval_num("new RegExp('b').exec('a😀b').index"), 3.0);
    // (`'\d'` in a JS string literal is just `d`, so a group is spelled plainly.)
    assert_eq!(
        eval("'a1b'.match(new RegExp('(1)'))[1]").to_string(),
        "1"
    );
}

#[test]
fn the_m_and_y_flags_anchor_lines_and_last_index() {
    // `m`: `^` and `$` also assert at line ends, and only there with the flag.
    assert_eq!(eval("String('a\nb'.match(/^b/))").to_string(), "null");
    assert_eq!(eval_num("'a\nb'.match(/^b/m).index"), 2.0);
    assert_eq!(eval_num("'a\nb'.match(/a$/m).index"), 0.0);
    assert_eq!(eval("'a\nb'.replace(/^/gm, '>')").to_string(), ">a\n>b");
    assert_eq!(eval("'a\nb'.replace(/$/gm, '<')").to_string(), "a<\nb<");
    assert_eq!(eval("'a\nb'.replace(/^b/m, 'X')").to_string(), "a\nX");
    assert_eq!(eval_num("'a\nb'.match(/^a$/m).index"), 0.0);
    // `y`: stateful like `g`, but the match must start exactly at `lastIndex`,
    // and a miss leaves the scan where it was instead of moving forward.
    assert_eq!(eval_num("var r = /a/y; r.exec('aa').index"), 0.0);
    assert_eq!(eval_num("var r = /a/y; r.exec('aa'); r.lastIndex"), 1.0);
    assert_eq!(eval_num("var r = /a/y; r.exec('aa'); r.exec('aa').index"), 1.0);
    assert_eq!(
        eval("var r = /a/y; r.exec('aa'); r.exec('aa'); r.exec('aa') + ',' + r.lastIndex")
            .to_string(),
        "null,0"
    );
    assert_eq!(
        eval("var r = /a/y; r.exec('ba') + ',' + r.lastIndex").to_string(),
        "null,0"
    );
    // (a `g` regex scans forward to the same text and finds it at 1)
    assert_eq!(eval_num("var r = /a/g; r.exec('ba').index"), 1.0);
    assert_eq!(eval_num("var r = /a/y; r.lastIndex = 1; r.exec('ba').index"), 1.0);
    assert_eq!(
        eval("var t = /a/y; [t.test('ba'), t.lastIndex].join()").to_string(),
        "false,0"
    );
    assert_eq!(
        eval("var t = /a/y; t.lastIndex = 1; [t.test('ba'), t.lastIndex].join()").to_string(),
        "true,2"
    );
    // `^` is still the string start without `m`, even when `lastIndex` moves on.
    assert_eq!(
        eval("var r = /^a/y; r.lastIndex = 1; r.exec('aa') + ''").to_string(),
        "null"
    );
    // `m` and `y` compose, in UTF-16 units too.
    assert_eq!(eval_num("var r = /^b/my; r.lastIndex = 2; r.exec('a\nb').index"), 2.0);
    assert_eq!(eval_num("var r = /b/y; r.lastIndex = 3; r.exec('a😀b').index"), 3.0);
    assert_eq!(eval_num("var r = /b/y; r.lastIndex = 3; r.exec('a😀b'); r.lastIndex"), 4.0);
    // `replace` honors the anchor as well.
    assert_eq!(eval("'ba'.replace(/a/y, 'X')").to_string(), "ba");
    assert_eq!(eval("'ab'.replace(/a/y, 'X')").to_string(), "Xb");
}

#[test]
fn match_all_starts_at_last_index_without_touching_it() {
    // With `g` the iteration starts where `lastIndex` points...
    assert_eq!(
        eval_num("var r = /a/g; r.lastIndex = 1; 'aa'.matchAll(r).length"),
        1.0
    );
    assert_eq!(
        eval_num("var r = /a/g; r.lastIndex = 1; 'aa'.matchAll(r)[0].index"),
        1.0
    );
    // ...and the original's state is left alone: the spec matches on a copy.
    assert_eq!(
        eval_num("var r = /a/g; r.lastIndex = 1; 'aa'.matchAll(r); r.lastIndex"),
        1.0
    );
    // A sticky copy keeps its anchor, so only contiguous matches come through.
    assert_eq!(
        eval_num("var r = /a/gy; r.lastIndex = 1; 'aab'.matchAll(r).length"),
        1.0
    );
    assert_eq!(
        eval_num("var r = /a/gy; r.lastIndex = 1; 'aba'.matchAll(r).length"),
        0.0
    );
    // Past the end there is nothing to find, and the state is still untouched.
    assert_eq!(
        eval("var r = /a/g; r.lastIndex = 9; 'aa'.matchAll(r).length + ',' + r.lastIndex")
            .to_string(),
        "0,9"
    );
    // A zero-width pattern shows the past-end miss for what it is: `$` would
    // otherwise match at the end of the string.
    assert_eq!(eval_num("var r = /$/g; 'aa'.matchAll(r).length"), 1.0);
    assert_eq!(eval_num("var r = /$/g; r.lastIndex = 9; 'aa'.matchAll(r).length"), 0.0);
    // Entry offsets stay in UTF-16 units counted from the string start.
    assert_eq!(
        eval_num("var r = /b/g; r.lastIndex = 2; 'a😀b'.matchAll(r)[0].index"),
        3.0
    );
    // Without `g` it still throws, whatever `lastIndex` says.
    assert_eq!(
        eval("var n = null; try { 'ab'.matchAll(/b/) } catch (e) { n = e.name } n").to_string(),
        "TypeError"
    );
}

#[test]
fn replace_honors_last_index_like_exec() {
    // A sticky regex starts where `exec` would, replaces that one match and
    // moves the state to its end.
    assert_eq!(
        eval("var r = /a/y; r.lastIndex = 1; 'ba'.replace(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "bX,2"
    );
    // Without a match there is nothing to replace and the state resets to 0.
    assert_eq!(
        eval("var r = /a/y; 'ba'.replace(r, 'X') + ',' + r.lastIndex").to_string(),
        "ba,0"
    );
    assert_eq!(
        eval("var r = /a/y; r.lastIndex = 9; 'ba'.replace(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "ba,0"
    );
    // A zero-width sticky match replaces in place and leaves `lastIndex` there.
    assert_eq!(
        eval("var r = /$/y; r.lastIndex = 2; 'ab'.replace(r, '!') + ',' + r.lastIndex")
            .to_string(),
        "ab!,2"
    );
    // A plain regex has no state: it finds the first match from the start and
    // leaves `lastIndex` alone (`lastIndex = 1` changes nothing here).
    assert_eq!(
        eval("var r = /a/; r.lastIndex = 1; 'ba'.replace(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "bX,1"
    );
    assert_eq!(
        eval("var r = /a/; 'ba'.replace(r, 'X') + ',' + r.lastIndex").to_string(),
        "bX,0"
    );
    // A global scan restarts at 0 and leaves the state at 0.
    assert_eq!(
        eval("var r = /a/g; r.lastIndex = 1; 'aa'.replace(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "XX,0"
    );
    assert_eq!(
        eval("var r = /a/gy; r.lastIndex = 1; 'aa'.replace(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "XX,0"
    );
    // The replacer sees the offset in UTF-16 units, and the state follows it.
    assert_eq!(
        eval("var r = /b/y; r.lastIndex = 3; 'a😀b'.replace(r, function(m, off) { return off; }) + ',' + r.lastIndex")
            .to_string(),
        "a😀3,4"
    );
    // A string pattern is still a plain one-off replacement.
    assert_eq!(eval("'a-a'.replace('a', 'X')").to_string(), "X-a");

    // Edges. A throwing replacer still propagates, and the state stays at the
    // match `exec` had already accepted.
    assert_eq!(
        eval("var r = /a/y; r.lastIndex = 1; var m = null; \
              try { 'ba'.replace(r, function() { throw new Error('boom') }) } catch (e) { m = e.message } \
              m + ',' + r.lastIndex")
            .to_string(),
        "boom,2"
    );
    // A miss never calls the replacer.
    assert_eq!(
        eval_num("var r = /a/y; var n = 0; 'ba'.replace(r, function() { n++ }); n"),
        0.0
    );
    // A `lastIndex` inside a surrogate pair rounds down, so the sticky match
    // starts at the pair and misses (as it would from the low surrogate).
    assert_eq!(
        eval("var r = /b/y; r.lastIndex = 2; 'a😀b'.replace(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "a😀b,0"
    );
    // A zero-width global pattern replaces at every position, then ends at 0.
    assert_eq!(
        eval("var r = /(?:)/g; 'ab'.replace(r, '-') + ',' + r.lastIndex").to_string(),
        "-a-b-,0"
    );
    // `m` and `y` compose here too.
    assert_eq!(
        eval("var r = /^b/my; r.lastIndex = 2; 'a\nb'.replace(r, 'X')").to_string(),
        "a\nX"
    );
}

#[test]
fn replace_all_needs_a_global_regex_and_expands_like_replace() {
    // A regex without `g` is refused: the call throws instead of quietly
    // replacing only the first match, and `y` alone is not enough.
    assert_eq!(
        eval("try { 'aba'.replaceAll(/a/, 'X'); 'no' } catch (e) { e.name }").to_string(),
        "TypeError"
    );
    assert_eq!(
        eval("try { 'aba'.replaceAll(/a/y, 'X'); 'no' } catch (e) { e.name }").to_string(),
        "TypeError"
    );
    // A string pattern is not a regex: it replaces every occurrence.
    assert_eq!(eval("'aba'.replaceAll('a', 'X')").to_string(), "XbX");

    // Every match, not one, from the start: `lastIndex` is never read — a
    // value past the end is no miss here — and the state ends at 0, `gy`
    // included.
    assert_eq!(
        eval("var r = /a/g; r.lastIndex = 9; 'aaa'.replaceAll(r, 'x') + ',' + r.lastIndex")
            .to_string(),
        "xxx,0"
    );
    assert_eq!(
        eval("var r = /a/g; r.lastIndex = 2; 'aaa'.replaceAll(r, 'x') + ',' + r.lastIndex")
            .to_string(),
        "xxx,0"
    );
    assert_eq!(
        eval("var r = /a/gy; r.lastIndex = 1; 'aaa'.replaceAll(r, 'x') + ',' + r.lastIndex")
            .to_string(),
        "xxx,0"
    );
    assert_eq!(
        eval("var r = /b/g; r.lastIndex = 1; 'abcb'.replaceAll(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "aXcX,0"
    );

    // Groups, `$&`, `$<name>` and `$$` come from the same expansion as
    // `replace`; an unmatched group expands to nothing.
    assert_eq!(
        eval("'a1 b2'.replaceAll(/([a-z])(\\d)/g, '$2$1')").to_string(),
        "1a 2b"
    );
    assert_eq!(eval("'abc'.replaceAll(/b/g, '[$&]')").to_string(), "a[b]c");
    assert_eq!(eval("'ab'.replaceAll(/(?<l>a)/g, '$<l>!')").to_string(), "a!b");
    assert_eq!(eval("'a.b'.replaceAll(/\\./g, '$$')").to_string(), "a$b");
    assert_eq!(eval("'x'.replaceAll(/(z)?x/g, '[$1]')").to_string(), "[]");

    // Edges: a miss changes nothing, a zero-width pattern inserts at every
    // position (ends included, like an empty string pattern), the flags are the
    // object's own, matches live in the engine's character space, and a missing
    // replacement is the string `undefined`.
    assert_eq!(
        eval("var r = /z/g; r.lastIndex = 1; 'abc'.replaceAll(r, 'X') + ',' + r.lastIndex")
            .to_string(),
        "abc,0"
    );
    assert_eq!(eval("'ab'.replaceAll(/(?:)/g, '-')").to_string(), "-a-b-");
    assert_eq!(eval("'ab'.replaceAll('', '-')").to_string(), "-a-b-");
    assert_eq!(
        eval("'aA'.replaceAll(new RegExp('a', 'gi'), 'X')").to_string(),
        "XX"
    );
    assert_eq!(eval("'a😀a'.replaceAll(/a/g, 'X')").to_string(), "X😀X");
    assert_eq!(eval("'aba'.replaceAll(/a/g)").to_string(), "undefinedbundefined");

    // A function replacement is called for every match, with the same
    // arguments `replace` passes: (match, p1…, offset, string).
    assert_eq!(
        eval(
            "'a1 b2'.replaceAll(/([a-z])(\\d)/g, function(m, c, d, off, str) { \
             return d + c + off + (str === 'a1 b2') })"
        )
        .to_string(),
        "1a0true 2b3true"
    );
    // Its result is stringified, and the state still ends at 0.
    assert_eq!(
        eval("var r = /a/g; r.lastIndex = 5; \
              'aba'.replaceAll(r, function() { return 7 }) + ',' + r.lastIndex")
            .to_string(),
        "7b7,0"
    );
    // A throwing callback propagates (as in `replace`), it does not become "".
    assert_eq!(
        eval("try { 'aba'.replaceAll(/a/g, function() { throw new Error('boom') }) } \
              catch (e) { e.message }")
            .to_string(),
        "boom"
    );
    // A string pattern reaches the callback as well (its own test covers the
    // arguments); it simply expands no `$`.
    assert_eq!(
        eval("'aba'.replaceAll('a', function() { return 'X' })").to_string(),
        "XbX"
    );
}

#[test]
fn a_string_pattern_calls_its_replacement_function() {
    // A string pattern has no capture groups: the callback gets
    // `(match, offset, string)` — three arguments, not four.
    assert_eq!(
        eval("'aba'.replace('a', function(m, off, s) { return off + m + (s === 'aba') })")
            .to_string(),
        "0atrueba"
    );
    assert_eq!(
        eval("'ab'.replaceAll('b', function() { return arguments.length })").to_string(),
        "a3"
    );
    // A regex with one group gets four (match, p1, offset, string).
    assert_eq!(
        eval("'ab'.replaceAll(/(b)/g, function() { return arguments.length })").to_string(),
        "a4"
    );
    // `replace` stops after the first occurrence, `replaceAll` calls once per
    // occurrence, and the offsets are UTF-16 units.
    assert_eq!(eval("'a-a'.replace('a', function(m, off) { return off })").to_string(), "0-a");
    assert_eq!(
        eval("'aaa'.replaceAll('a', function(m, off) { return off })").to_string(),
        "012"
    );
    assert_eq!(
        eval("'a😀b'.replaceAll('b', function(m, off) { return off })").to_string(),
        "a😀3"
    );
    // An empty pattern calls at the positions a plain replacement inserts at.
    assert_eq!(eval("'ab'.replace('', function() { return '-' })").to_string(), "-ab");
    assert_eq!(
        eval("'ab'.replaceAll('', function() { return '-' })").to_string(),
        "-a-b-"
    );
    // A string pattern expands no `$`, with or without a callback.
    assert_eq!(eval("'aba'.replaceAll('a', '$&')").to_string(), "$&b$&");
    assert_eq!(
        eval("'aba'.replaceAll('a', function(m) { return '$&' + m })").to_string(),
        "$&ab$&a"
    );
    // No occurrence: the callback is never called and the text is untouched.
    assert_eq!(
        eval("var n = 0; 'ab'.replaceAll('zz', function() { n++; return 'X' }) + ',' + n")
            .to_string(),
        "ab,0"
    );
    // `replace` calls once even when the pattern matches twice.
    assert_eq!(
        eval("var n = 0; 'aa'.replace('a', function() { n++; return 'X' }) + ',' + n")
            .to_string(),
        "Xa,1"
    );
    // A callback result is stringified, `undefined` included, and a missing
    // replacement is the string `undefined` on this path too.
    assert_eq!(
        eval("'ab'.replace('a', function() { return undefined })").to_string(),
        "undefinedb"
    );
    assert_eq!(eval("'aba'.replaceAll('a')").to_string(), "undefinedbundefined");
    // Offsets count UTF-16 units, an astral character included, and an empty
    // pattern on an empty string inserts once.
    assert_eq!(
        eval("'😀😀'.replaceAll('😀', function(m, off) { return off })").to_string(),
        "02"
    );
    assert_eq!(eval("''.replaceAll('', '-')").to_string(), "-");
    // A throwing callback propagates through both methods.
    assert_eq!(
        eval("try { 'aba'.replace('a', function() { throw new Error('boom') }) } \
              catch (e) { e.message }")
            .to_string(),
        "boom"
    );
    assert_eq!(
        eval("try { 'aba'.replaceAll('a', function() { throw new Error('boom') }) } \
              catch (e) { e.message }")
            .to_string(),
        "boom"
    );
}

#[test]
fn replacement_expands_prefix_suffix_and_two_digit_groups() {
    // `$` followed by a backtick is the text before the match, `$'` the text
    // after it (in UTF-16 units, like every other offset here).
    assert_eq!(eval("'abc'.replace(/b/, \"[$`]\")").to_string(), "a[a]c");
    assert_eq!(eval("'abc'.replace(/b/, \"[$']\")").to_string(), "a[c]c");
    assert_eq!(
        eval("'abc'.replace(/(b)/, \"<$`|$&|$'>\")").to_string(),
        "a<a|b|c>c"
    );
    assert_eq!(eval("'aba'.replaceAll(/b/g, \"[$`]\")").to_string(), "a[a]a");
    // A two-digit reference wins when that many groups exist…
    assert_eq!(
        eval("'abcdefghij'.replace(/(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)/, '$10')").to_string(),
        "j"
    );
    assert_eq!(
        eval("'abcdefghijkl'.replace(/(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)(l)/, '[$12]')")
            .to_string(),
        "[l]"
    );
    // …and falls back to group 1 plus the literal digit when it does not; a
    // reference to no group at all stays literal.
    assert_eq!(eval("'ab'.replace(/(a)(b)/, '$12')").to_string(), "a2");
    assert_eq!(eval("'ab'.replace(/(a)/, '$99')").to_string(), "$99b");
    // `$01`…`$09` are groups 1…9 — a leading zero is not group 0 — and a
    // leading-zero reference with no such group stays literal, `$0`/`$00` too.
    assert_eq!(eval("'ab'.replace(/(a)/, '[$01]')").to_string(), "[a]b");
    assert_eq!(
        eval("'abcdefghi'.replace(/(a)(b)(c)(d)(e)(f)(g)(h)(i)/, '$09')").to_string(),
        "i"
    );
    assert_eq!(eval("'ab'.replace(/(a)/, '[$010]')").to_string(), "[a0]b");
    assert_eq!(eval("'ab'.replace(/a/, '$01')").to_string(), "$01b");
    assert_eq!(eval("'ab'.replace(/(a)/, '[$0]')").to_string(), "[$0]b");
    assert_eq!(eval("'ab'.replace(/(a)/, '$00')").to_string(), "$00b");
    // Remaining edges, each checked against the same expression in node:
    // an unknown named capture is empty when the pattern has named captures,
    // literal when it has none, `$<` with no `>` is literal, and a trailing `$`
    // is literal too.
    assert_eq!(eval("'a'.replace(/(?<n>a)/, '[$<zzz>]')").to_string(), "[]");
    assert_eq!(eval("'a'.replace(/a/, '[$<zzz>]')").to_string(), "[$<zzz>]");
    assert_eq!(eval("'a'.replace(/(?<n>a)/, '$<n')").to_string(), "$<n");
    assert_eq!(eval("'a'.replace(/(?<n>a)/, '$<n>x')").to_string(), "ax");
    assert_eq!(eval("'ab'.replace(/a/, 'x$')").to_string(), "x$b");
    assert_eq!(eval("'ab'.replace(/(a)/, '[$1x]')").to_string(), "[ax]b");
    // Zero-width matches take their prefix and suffix from the match position.
    assert_eq!(
        eval("'ab'.replace(/(?:)/, \"<$`|$'>\")").to_string(),
        "<|ab>ab"
    );
    assert_eq!(eval("'ab'.replace(/$/, \"<$`|$'>\")").to_string(), "ab<ab|>");
    // The one-digit and escaping forms are untouched by that.
    assert_eq!(eval("'ab'.replace(/(a)/, '$1$1')").to_string(), "aab");
    assert_eq!(eval("'a'.replace(/a/, '$$1')").to_string(), "$1");
}

#[test]
fn replacement_functions_receive_the_named_groups_last() {
    // A pattern with named captures adds the `groups` object as the last
    // argument: six for `(match, p1, p2, offset, string, groups)`.
    assert_eq!(
        eval("'a1'.replace(/(?<l>[a-z])(\\d)/, function() { return arguments.length })")
            .to_string(),
        "6"
    );
    // Without named captures there is no such argument (five), and a string
    // pattern has the three-argument form its own test covers.
    assert_eq!(
        eval("'a1'.replace(/([a-z])(\\d)/, function() { return arguments.length })").to_string(),
        "5"
    );
    // It really is last, and it carries the named captures.
    assert_eq!(
        eval("'a1'.replace(/(?<l>[a-z])(\\d)/, function(m, p1, p2, off, str, g) { \
              return g.l + '|' + p1 + '|' + (g === undefined) })")
            .to_string(),
        "a|a|false"
    );
    // A name that did not participate is present but `undefined`.
    assert_eq!(
        eval("'x'.replace(/(?<l>z)?x/, function(m, p1, off, str, g) { \
              return String(g.l) + '|' + ('l' in g) + '|' + Object.keys(g).length })")
            .to_string(),
        "undefined|true|1"
    );
    // `replaceAll` passes it for every match, and `exec` still reports the same
    // object on its result.
    assert_eq!(
        eval("'a1 b2'.replaceAll(/(?<l>[a-z])(?<d>\\d)/g, function(m, l, d, off, str, g) { \
              return g.d + g.l })")
            .to_string(),
        "1a 2b"
    );
    assert_eq!(eval("'a1'.match(/(?<l>[a-z])(\\d)/).groups.l").to_string(), "a");
    // A fresh object per match, not one shared between them (node gives the
    // same `2:false`).
    assert_eq!(
        eval("var ids = []; 'aa'.replaceAll(/(?<l>a)/g, function(m, p, off, str, g) { \
              ids.push(g); return 'a' }); ids.length + ':' + (ids[0] === ids[1])")
            .to_string(),
        "2:false"
    );
    // The argument is an object of its own, not the match or the string.
    assert_eq!(
        eval("'x'.replace(/(?<l>x)/, function(m, p1, off, str, g) { \
              return typeof g + '|' + (g === this) })")
            .to_string(),
        "object|false"
    );
}

#[test]
fn documented_import_limits_match_the_engine() {
    // `docs/standards/js.md`: the promise settles synchronously and microtasks
    // are drained at the end of `run`, so an `Ident`/`Member` trailing
    // expression reads the post-drain value while a computed one does not.
    let modules = [("dyn", "export const n = 7;")];
    assert_eq!(
        eval_with_modules(
            "var t = 0; import('dyn').then(function () { t = 1 }); t",
            &modules
        )
        .to_string(),
        "1"
    );
    assert_eq!(
        eval_with_modules(
            "var o = { v: 0 }; import('dyn').then(function () { o.v = 1 }); o.v",
            &modules
        )
        .to_string(),
        "1"
    );
    assert_eq!(
        eval_with_modules(
            "var t = 0; import('dyn').then(function () { t = 1 }); String(t)",
            &modules
        )
        .to_string(),
        "0"
    );
}

#[test]
fn documented_limits_match_the_engine() {
    // The limits `docs/standards/js.md` states, pinned so a stale sentence
    // cannot stand in the document for long.
    // Generators: `yield*` is one yield of the iterable's string form, a
    // delegated generator is yielded as an object, `yield` as an assignment
    // target parses and as an update target is a syntax error.
    assert_eq!(
        eval("function* g() { yield* [1, 2] } var it = g(); var a = it.next(); \
              var b = it.next(); a.value + '/' + String(a.done) + '|' + String(b.done)")
            .to_string(),
        "1,2/false|true"
    );
    assert_eq!(
        eval("function* inner() { yield 1 } function* outer() { yield* inner() } \
              typeof outer().next().value")
            .to_string(),
        "object"
    );
    assert_eq!(
        eval("try { eval('function* g() { yield 1 = 2; }'); 'parsed' } catch (e) { e.name }")
            .to_string(),
        "parsed"
    );
    assert_eq!(
        eval("try { eval('function* g() { yield++; }'); 'parsed' } catch (e) { e.name }")
            .to_string(),
        "SyntaxError"
    );
    // Destructuring: a computed key runs three times (once for the binding,
    // twice more for the `...rest` exclusion set).
    assert_eq!(
        eval("var n = 0; var { [(n++, 'a')]: v, ...rest } = { a: 1, b: 2 }; String(n)")
            .to_string(),
        "3"
    );
    // Strings: a *string* pattern calls its replacement function, with
    // `(match, offset, string)` and no groups.
    assert_eq!(
        eval("'a'.replace('a', function (m, off, s) { return m + '|' + off + '|' + s; })")
            .to_string(),
        "a|0|a"
    );
    assert_eq!(
        eval("'aa'.replaceAll('a', function (m, off, s) { return off; })").to_string(),
        "01"
    );
}

#[test]
fn typed_arrays_buffers_and_views_inherit_their_constructor_prototype() {
    // Each kind of typed array, and both buffer classes, reports the prototype
    // of its constructor and passes `instanceof` — the class name resolves to
    // the constructor's canonical prototype object, and the chain goes on to
    // `Object.prototype`. Their methods stay per instance (see the docs), so
    // this test pins the identity, not a copied method.
    for kind in [
        "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array",
        "Int32Array", "Uint32Array", "Float32Array", "Float64Array",
    ] {
        assert_eq!(
            eval(&format!(
                "var t = new {kind}(2); Object.getPrototypeOf(t) === {kind}.prototype \
                 && (t instanceof {kind}) \
                 && Object.getPrototypeOf(Object.getPrototypeOf(t)) === Object.prototype \
                 && typeof t.slice === 'function'"
            ))
            .to_string(),
            "true",
            "{kind}"
        );
    }
    assert_eq!(
        eval("var b = new ArrayBuffer(3); Object.getPrototypeOf(b) === ArrayBuffer.prototype \
              && (b instanceof ArrayBuffer) && b.slice(1).byteLength")
            .to_string(),
        "2"
    );
    assert_eq!(
        eval("var v = new DataView(new ArrayBuffer(2)); \
              Object.getPrototypeOf(v) === DataView.prototype && (v instanceof DataView) \
              && ('getUint8' in v)")
            .to_string(),
        "true"
    );
}

#[test]
fn object_get_prototype_of_reflects_a_real_chain() {
    // Every value in an expression below was checked against node 24.
    // A plain object and an array answer their class prototype, which differ;
    // the object prototype is where that chain ends.
    assert_eq!(
        eval("Object.getPrototypeOf({}) === Object.prototype").to_string(),
        "true"
    );
    assert_eq!(
        eval("Object.getPrototypeOf(Object.prototype) === null").to_string(),
        "true"
    );
    assert_eq!(
        eval("Object.getPrototypeOf([]) === Array.prototype").to_string(),
        "true"
    );
    assert_eq!(
        eval("Object.getPrototypeOf([]) === Object.getPrototypeOf({})").to_string(),
        "false"
    );
    // A plain object is not itself null-prototyped: the question is testable.
    assert_eq!(eval("Object.getPrototypeOf({}) === null").to_string(), "false");
    // An explicit null stops the chain instead of falling back to the class,
    // and a prototype that was set is the one reported (and inherited from).
    assert_eq!(
        eval("var x = {}; Object.setPrototypeOf(x, null); \
              Object.getPrototypeOf(x) === null && (x instanceof Object) === false")
            .to_string(),
        "true"
    );
    assert_eq!(
        eval("var p = {a: 1}; var x = Object.setPrototypeOf({}, p); \
              Object.getPrototypeOf(x) === p && x.a")
            .to_string(),
        "1"
    );
    // `instanceof` walks the same chain.
    assert_eq!(eval("({}) instanceof Object").to_string(), "true");
    assert_eq!(eval("[] instanceof Object").to_string(), "true");
    // The `groups` object the spec gives a null prototype has one, both from a
    // replacement callback and from `exec`'s result.
    assert_eq!(
        eval("'x'.replace(/(?<l>x)/, function(m, p, off, str, g) { \
              return Object.getPrototypeOf(g) === null })")
            .to_string(),
        "true"
    );
    assert_eq!(
        eval("Object.getPrototypeOf('a1'.match(/(?<l>[a-z])(\\d)/).groups) === null")
            .to_string(),
        "true"
    );
    // `Object.create(null)` builds an object with no prototype at all: nothing
    // to report and nothing to be an instance of. (Its own properties still
    // work; the engine's synthesized `toString` is not an inherited member.)
    assert_eq!(
        eval("var n = Object.create(null); n.a = 1; \
              Object.getPrototypeOf(n) === null && (n instanceof Object) === false && n.a")
            .to_string(),
        "1"
    );
    // A prototype has to be an object or null, and a cycle is refused instead of
    // hanging every later lookup; a refused call leaves the object as it was.
    assert_eq!(
        eval("function thrown(f) { try { f(); return 'no' } catch (e) { return e.name } } \
              thrown(function() { Object.setPrototypeOf({}, 5) }) + '|' + \
              thrown(function() { var a = {}; Object.setPrototypeOf(a, a) }) + '|' + \
              thrown(function() { var a = {}, b = {}; Object.setPrototypeOf(a, b); \
                                  Object.setPrototypeOf(b, a) })")
            .to_string(),
        "TypeError|TypeError|TypeError"
    );
    assert_eq!(
        eval("var x = {}; try { Object.setPrototypeOf(x, 5) } catch (e) {} \
              Object.getPrototypeOf(x) === Object.prototype")
            .to_string(),
        "true"
    );
    // Instances of Date, Map and Set inherit from their constructor's prototype:
    // the reported prototype is `X.prototype` itself and `instanceof` holds,
    // while their methods still work.
    assert_eq!(
        eval("var d = new Date(0); Object.getPrototypeOf(d) === Date.prototype \
              && (d instanceof Date) && d.getTime()")
            .to_string(),
        "0"
    );
    assert_eq!(
        eval("var m = new Map(); m.set('a', 1); \
              Object.getPrototypeOf(m) === Map.prototype && (m instanceof Map) && m.get('a')")
            .to_string(),
        "1"
    );
    assert_eq!(
        eval("var s = new Set([1, 2]); Object.getPrototypeOf(s) === Set.prototype \
              && (s instanceof Set) && s.has(2)")
            .to_string(),
        "true"
    );
    // `in` walks the same chain as member lookup, so an inherited method is
    // found — as the property itself, not a copy — and a missing name is not.
    assert_eq!(
        eval("var d = new Date(0); ('getTime' in d) && (d.getTime === Date.prototype.getTime) \
              && ('get' in new Map()) && ('add' in new Set()) \
              && !('nope' in d) && !('toString' in Object.create(null))")
            .to_string(),
        "true"
    );
    // Arrays are the other class whose prototype carries members: they are
    // reported by `in` too.
    assert_eq!(
        eval("('indexOf' in [1]) && ('forEach' in [])").to_string(),
        "true"
    );
    // The walk continues beyond the class prototype itself: what lies over
    // `Date.prototype` is inherited too (and the prototype is put back).
    assert_eq!(
        eval("var d = new Date(0); var saved = Object.getPrototypeOf(Date.prototype); \
              Object.setPrototypeOf(Date.prototype, {extra: 1}); \
              var found = 'extra' in d; \
              Object.setPrototypeOf(Date.prototype, saved); found")
            .to_string(),
        "true"
    );
}

#[test]
fn split_and_match_agree_with_the_m_and_y_flags() {
    // `split` is never restricted by stickiness (the spec splits with a sticky
    // copy retried at every index) and ignores `lastIndex`.
    assert_eq!(eval("'a-b'.split(/-/y).join('|')").to_string(), "a|b");
    assert_eq!(eval("'a-b'.split(/-/my).join('|')").to_string(), "a|b");
    assert_eq!(
        eval("var r = /-/gy; r.lastIndex = 1; 'a-b'.split(r).join('|')").to_string(),
        "a|b"
    );
    // A multiline separator works as a plain scan; the zero-width match does
    // not eat the newline, so it stays in the piece before it (as in JS).
    assert_eq!(eval("'a\nb'.split(/^/m).join('|')").to_string(), "|a\n|b");
    assert_eq!(eval("'a😀b'.split(/😀/y).join('|')").to_string(), "a|b");
    // A non-global sticky `match` is `exec`: it starts at `lastIndex` and leaves
    // the state where exec would.
    assert_eq!(
        eval_num("var r = /a/y; r.lastIndex = 1; 'ba'.match(r).index"),
        1.0
    );
    assert_eq!(
        eval("var r = /a/y; r.lastIndex = 1; 'ba'.match(r); r.lastIndex").to_string(),
        "2"
    );
    assert_eq!(
        eval("var r = /a/y; r.lastIndex = 2; 'ba'.match(r) + ',' + r.lastIndex").to_string(),
        "null,0"
    );
    // A global `match` keeps its own scan from the start and resets `lastIndex`.
    assert_eq!(
        eval("var r = /a/gy; r.lastIndex = 2; 'aa'.match(r).length + ',' + r.lastIndex")
            .to_string(),
        "2,0"
    );
    assert_eq!(
        eval("var r = /a/g; r.lastIndex = 2; 'aa'.match(r).length + ',' + r.lastIndex")
            .to_string(),
        "2,0"
    );
    // A string pattern still behaves as a fresh regex.
    assert_eq!(eval_num("'abc'.match('b').index"), 1.0);
}

#[test]
fn a_trailing_member_read_does_not_run_the_call_twice() {
    // `run_body` re-reads a trailing member expression after draining
    // microtasks. That is only safe for a pure chain: `r.exec(s).index` as the
    // last statement of a program used to run `exec` twice, which `lastIndex`
    // makes visible (index 1 instead of 0, a skipped match).
    assert_eq!(
        eval_num("var n = 0; function f(){ n++; return { get a(){ return n } } }; f().a"),
        1.0
    );
    assert_eq!(eval_num("var r = /a/g; r.exec('aaa').index"), 0.0);
    assert_eq!(eval_num("var r = /a/g; r.exec('aaa').index; r.lastIndex"), 1.0);
    // Pure trailing reads still get the re-read (post-microtask state).
    assert_eq!(eval_num("var o = {a: 3}; o.a"), 3.0);
    assert_eq!(eval_num("var o = {a: 4}; o['a']"), 4.0);
    // A computed key that is a call is not pure either.
    assert_eq!(
        eval_num("var n = 0; function k(){ n++; return 'a' }; var o = {a: 5}; o[k()] + n"),
        6.0
    );
}

#[test]
fn exec_and_test_honor_last_index_with_the_g_flag() {
    // `g` makes matching stateful: exec resumes at `lastIndex`, writes the end
    // of the match back into it, and resets it on a miss. Values are UTF-16
    // units, so the second `a` of `a😀a` is at 3 and its end at 4.
    assert_eq!(eval_num("var r = /a/g; r.exec('a😀a').index"), 0.0);
    assert_eq!(eval_num("var r = /a/g; r.exec('a😀a'); r.lastIndex"), 1.0);
    assert_eq!(eval_num("var r = /a/g; r.exec('a😀a'); r.exec('a😀a').index"), 3.0);
    assert_eq!(eval_num("var r = /a/g; r.exec('a😀a'); r.exec('a😀a'); r.lastIndex"), 4.0);
    assert_eq!(
        eval("var r = /a/g; r.exec('a😀a'); r.exec('a😀a'); r.exec('a😀a') + ''").to_string(),
        "null"
    );
    assert_eq!(
        eval_num("var r = /a/g; r.exec('a😀a'); r.exec('a😀a'); r.exec('a😀a'); r.lastIndex"),
        0.0
    );
    // `test` shares that state: the second call starts after the first match.
    assert_eq!(
        eval("var t = /b/g; [t.test('ab'), t.lastIndex, t.test('ab'), t.lastIndex].join()")
            .to_string(),
        "true,2,false,0"
    );
    // A hand-set `lastIndex` is where the scan starts...
    assert_eq!(eval_num("var p = /a/g; p.lastIndex = 2; p.exec('a😀a').index"), 3.0);
    // ...including exactly at the end, where `$` still matches zero-width.
    assert_eq!(eval_num("var z = /$/g; z.lastIndex = 3; z.exec('abc').index"), 3.0);
    // Past the end is a miss (and a reset), never a scan backwards.
    assert_eq!(
        eval("var q = /a/g; q.lastIndex = 99; q.exec('abc') + ',' + q.lastIndex").to_string(),
        "null,0"
    );
    // `lastIndex` is coerced the way JS does: truncated, clamped at 0, NaN is 0,
    // a string is a number.
    assert_eq!(eval_num("var r = /a/g; r.lastIndex = 1.9; r.exec('aaa').index"), 1.0);
    assert_eq!(eval_num("var r = /a/g; r.lastIndex = -5; r.exec('aaa').index"), 0.0);
    assert_eq!(eval_num("var r = /a/g; r.lastIndex = '2'; r.exec('aaa').index"), 2.0);
    assert_eq!(eval_num("var r = /a/g; r.lastIndex = NaN; r.exec('aaa').index"), 0.0);
    // A zero-width global match does not advance, so it repeats (as in JS).
    assert_eq!(
        eval("var z = /$/g; var a = z.exec('ab').index; var b = z.exec('ab').index; [a, b, z.lastIndex].join()")
            .to_string(),
        "2,2,2"
    );
    // The state belongs to the regex object, so it carries across strings.
    assert_eq!(
        eval("var r = /a/g; r.exec('aa'); r.exec('a') + ',' + r.lastIndex").to_string(),
        "null,0"
    );
    // Without `g` nothing is read or written: the match always starts at the
    // beginning and `lastIndex` stays where it was.
    assert_eq!(eval_num("var n = /a/; n.lastIndex = 2; n.exec('aa').index"), 0.0);
    assert_eq!(eval_num("var n = /a/; n.test('aa'); n.lastIndex"), 0.0);
    assert_eq!(
        eval("var m = /a/; m.lastIndex = 2; m.lastIndex").to_string(),
        "2"
    );
    // A global `match` runs its own scan from the start and resets `lastIndex`,
    // as JS does (see `split_and_match_agree_with_the_m_and_y_flags` for the
    // sticky and non-global cases).
    assert_eq!(
        eval("var g = /b/g; g.lastIndex = 2; 'ab'.match(g).join() + ',' + g.lastIndex")
            .to_string(),
        "b,0"
    );
}

#[test]
fn match_all_entries_carry_groups_and_utf16_indices() {
    // Each entry is the `exec` shape: match, one slot per group, `index` and
    // `input`, with the offset in UTF-16 units like every other index.
    assert_eq!(eval_num("'a😀b'.matchAll(/(b)/g).length"), 1.0);
    assert_eq!(eval_num("'a😀b'.matchAll(/(b)/g)[0].length"), 2.0);
    assert_eq!(eval("'a😀b'.matchAll(/(b)/g)[0][1]").to_string(), "b");
    assert_eq!(eval_num("'a😀b'.matchAll(/(b)/g)[0].index"), 3.0);
    assert_eq!(eval("'a😀b'.matchAll(/(b)/g)[0].input").to_string(), "a😀b");
    assert_eq!(
        eval("'a😀b'.matchAll(/(?<x>b)/g)[0].groups.x").to_string(),
        "b"
    );
    // A second match, past a pair, reports the unit offset too.
    assert_eq!(eval_num("'a😀ba😀b'.matchAll(/b/g)[1].index"), 7.0);
    // A group that does not participate is `undefined`, as in `exec`.
    assert_eq!(
        eval("'ab'.matchAll(/a(x)?b/g)[0][1]").to_string(),
        "undefined"
    );
    assert_eq!(eval_num("'xyz'.matchAll(/b/g).length"), 0.0);
    // Without `g` the spec throws, and a string argument has no `g` either.
    assert_eq!(
        eval("var n = null; try { 'ab'.matchAll(/b/) } catch (e) { n = e.name } n").to_string(),
        "TypeError"
    );
    assert_eq!(
        eval("var n = null; try { 'ab'.matchAll('b') } catch (e) { n = e.name } n").to_string(),
        "TypeError"
    );
}

#[test]
fn string_offsets_are_utf16_units() {
    // Same index space as `.length`: `a😀b` is 4 units, so `b` starts at unit 3.
    // `[1]` is the pair's first unit (the whole character here, since a lone
    // surrogate is not representable), `[2]` its second unit, `[3]` is `b`.
    assert_eq!(eval("'a😀b'[1]").to_string(), "😀");
    assert_eq!(eval("'a😀b'[2]").to_string(), "");
    assert_eq!(eval("'a😀b'[3]").to_string(), "b");
    assert_eq!(eval("'a😀b'[4]").to_string(), "undefined");
    assert_eq!(eval("'a😀b'.charAt(0)").to_string(), "a");
    assert_eq!(eval("'a😀b'.charAt(2)").to_string(), "");
    assert_eq!(eval("'a😀b'.charAt(3)").to_string(), "b");
    assert_eq!(eval_num("'a😀b'.charCodeAt(1)"), 0xD83D as f64);
    assert_eq!(eval_num("'a😀b'.charCodeAt(2)"), 0xDE00 as f64);
    assert_eq!(eval_num("'a😀b'.charCodeAt(3)"), 98.0);
    assert_eq!(eval_num("'a😀b'.codePointAt(1)"), 128_512.0);
    assert_eq!(eval("'a😀b'.slice(1, 3)").to_string(), "😀");
    assert_eq!(eval("'a😀b'.slice(1)").to_string(), "😀b");
    assert_eq!(eval("'a😀b'.slice(-1)").to_string(), "b");
    assert_eq!(eval("'a😀b'.substring(1, 3)").to_string(), "😀");
    assert_eq!(eval("'a😀b'.substring(3, 1)").to_string(), "😀");
    assert_eq!(eval("'a😀b'.substr(1, 2)").to_string(), "😀");
    assert_eq!(eval("'a😀b'.at(1)").to_string(), "😀");
    assert_eq!(eval_num("'a😀b'.indexOf('b')"), 3.0);
    assert_eq!(eval_num("'a😀b'.indexOf('b', 2)"), 3.0);
    assert_eq!(eval_num("'a😀b'.indexOf('😀')"), 1.0);
    assert_eq!(eval_num("'a😀b'.indexOf('a', 1)"), -1.0);
    // Edge cases of the same index space.
    assert_eq!(eval_num("'a😀b'.indexOf('a', -1)"), 0.0);
    assert_eq!(eval_num("'a😀b'.indexOf('', 99)"), 4.0);
    assert_eq!(eval("isNaN('😀'.charCodeAt(2))").to_string(), "true");
    assert_eq!(eval("'a😀b'.codePointAt(4)").to_string(), "undefined");
    assert_eq!(eval_num("''.split('').length"), 0.0);
    assert_eq!(eval("'a😀b'.substring(0, 99)").to_string(), "a😀b");
    assert_eq!(eval("'a😀b'.slice(3)").to_string(), "b");
}

#[test]
fn regex_indices_and_padding_count_utf16_units() {
    // A match reports its offset in the same units as `indexOf`.
    assert_eq!(
        eval_num("'a😀b'.match(/b/).index"),
        eval_num("'a😀b'.indexOf('b')")
    );
    assert_eq!(eval_num("'a😀b'.match(/b/).index"), 3.0);
    assert_eq!(eval_num("/b/.exec('a😀b').index"), 3.0);
    assert_eq!(eval_num("'a😀b'.search('b')"), 3.0);
    assert_eq!(eval("'a😀b'.matchAll(/b/g)[0].index").to_string(), "3");
    // The replacer's offset argument is in units too.
    assert_eq!(
        eval("'a😀b'.replace(/b/, function(m, off) { return off; })").to_string(),
        "a😀3"
    );
    // Padding targets and `split('')` count units, not characters.
    assert_eq!(eval("'a😀b'.padStart(6, '.')").to_string(), "..a😀b");
    assert_eq!(eval("'a😀b'.padEnd(6, '.')").to_string(), "a😀b..");
    assert_eq!(eval("'a😀b'.padStart(4)").to_string(), "a😀b");
    assert_eq!(eval_num("'a😀b'.padStart(6, '.').length"), 6.0);
    assert_eq!(eval_num("'a😀b'.split('').length"), 4.0);
    assert_eq!(eval("'a😀b'.split('').join('|')").to_string(), "a|😀||b");

    // Edges: a group's offset, a zero-width match at each end, and a pad that
    // cannot fill exactly (a cut inside a surrogate pair leaves the result one
    // unit short rather than inventing half a character).
    assert_eq!(
        eval("'a😀b'.replace(/(b)/, function(m, g, off) { return g + off; })").to_string(),
        "a😀b3"
    );
    assert_eq!(
        eval("'a😀b'.replace(/^/, function(m, off) { return off; })").to_string(),
        "0a😀b"
    );
    assert_eq!(eval_num("'a😀b'.match(/$/).index"), 4.0);
    assert_eq!(eval("'a'.padStart(2, '😀')").to_string(), "a");
    assert_eq!(eval("'a'.padEnd(2, '😀')").to_string(), "a");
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
    assert_eq!(eval("let m = new Map([['a', 1]]); m.keys().next().value").to_string(), "a");
    assert_eq!(eval_num("let m = new Map([['a', 1], ['b', 2]]); m.values().next().value"), 1.0);
    assert_eq!(eval_num("let m = new Map([['a', 1]]); m.entries().next().value[1]"), 1.0);
    // Set: dedupes, has/delete, a live `size`, and chaining off `add`.
    assert_eq!(eval_num("let s = new Set([1, 1, 2]); s.size"), 2.0);
    assert_eq!(eval("let s = new Set([1, 1, 2]); s.has(2)").to_string(), "true");
    assert_eq!(eval_num("let s = new Set(); s.add(1).add(2); s.size"), 2.0);
    assert_eq!(eval("let s = new Set([1]); s.delete(1)").to_string(), "true");
    assert_eq!(eval("let s = new Set([1]); s.delete(2)").to_string(), "false");
    assert_eq!(eval_num("let s = new Set([1, 2]); let it = s.values(); it.next(); it.next().value"), 2.0);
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
fn proxy_traps_get_set_has_delete_ownkeys_apply_construct() {
    let v = eval(
        "var log = ''; \
         var target = { a: 1 }; \
         var p = new Proxy(target, { \
           get: function (t, k, r) { log = log + 'get:' + k + ';'; return k === 'virtual' ? 42 : t[k]; }, \
           set: function (t, k, v) { log = log + 'set:' + k + ';'; t[k] = v * 2; return true; }, \
           has: function (t, k) { return k === 'hidden' ? true : k in t; }, \
           deleteProperty: function (t, k) { log = log + 'del:' + k + ';'; return delete t[k]; }, \
           ownKeys: function (t) { return ['a', 'virtual']; } \
         }); \
         var got = p.a; \
         var virt = p.virtual; \
         p.b = 5; \
         var doubled = target.b; \
         var hasHidden = 'hidden' in p; \
         var hasA = 'a' in p; \
         var own = Reflect.ownKeys(p).join(','); \
         var delOk = delete p.a; \
         var delGone = !('a' in target); \
         var keys = Object.keys(p).join(','); \
         var fn = new Proxy(function (x) { return x + 1; }, { apply: function (t, thisArg, args) { return t.apply(thisArg, args) * 10; } }); \
         var applied = fn(2); \
         function C(n) { this.n = n; } \
         var PC = new Proxy(C, { construct: function (t, args) { return new t(args[0] + 1); } }); \
         var made = new PC(4); \
         var ea = new Proxy([], {}); \
         var ta = new Proxy([1, 2], {}); \
         [typeof p, log, got, virt, doubled, hasHidden, hasA, own, delOk, delGone, keys, \
          applied, made.n, made instanceof C, Array.isArray(ea), ta.length].join('|')",
    );
    assert_eq!(
        v.to_string(),
        "object|get:a;get:virtual;set:b;del:a;|1|42|10|true|true|a,virtual|true|true|a,virtual|30|5|true|true|2"
    );
}

#[test]
fn proxy_built_inline_in_an_array_literal() {
    // The proxy wrapper of an array literal keeps the target's `length`.
    let v = eval(
        "var p = new Proxy({ a: 1 }, {}); \
         [typeof p, Array.isArray(new Proxy([], {})), new Proxy([1, 2], {}).length].join('|')",
    );
    assert_eq!(v.to_string(), "object|true|2");
}

#[test]
fn proxy_state_is_not_shared_with_a_recycled_object() {
    // A proxy's target/handler must belong to it alone: a freed object's
    // address can be reused by the next allocation (here a fresh array
    // literal), which must not inherit anyone's traps.
    let v = eval(
        "var trapped = 0; var leaked = 0; \
         for (var i = 0; i < 200; i = i + 1) { \
           var t = {}; t.a = i; \
           var p = new Proxy(t, { get: function (x, k) { return 'T'; } }); \
           if (p.a === 'T') { trapped = trapped + 1; } \
           p = null; \
           var fresh = [1, 2, 3]; \
           if (fresh.length !== 3 || fresh.join(',') !== '1,2,3' || fresh.a !== undefined) { \
             leaked = leaked + 1; \
           } \
         } \
         trapped + '-' + leaked",
    );
    assert_eq!(v.to_string(), "200-0");
}

#[test]
fn intl_collator_and_number_format() {
    let v = eval(
        "var nf = new Intl.NumberFormat('en-US'); \
         var fixed = new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 }); \
         var money = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }); \
         var jpy = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'JPY' }); \
         var pct0 = new Intl.NumberFormat('en-US', { style: 'percent' }); \
         var pct1 = new Intl.NumberFormat('en-US', { style: 'percent', maximumFractionDigits: 1 }); \
         var plain = new Intl.NumberFormat('en-US', { useGrouping: false }); \
         var ro = nf.resolvedOptions(); \
         var c = new Intl.Collator(); \
         var b = new Intl.Collator('en', { sensitivity: 'base' }); \
         var ac = new Intl.Collator('fr', { sensitivity: 'accent' }); \
         var nu = new Intl.Collator(undefined, { numeric: true }); \
         var ip = new Intl.Collator(undefined, { ignorePunctuation: true }); \
         var co = b.resolvedOptions(); \
         [typeof Intl.Collator, \
          typeof Intl.NumberFormat, \
          c.compare('a', 'b') < 0, \
          c.compare('x', 'x') === 0, \
          c.compare('a', 'A') === 0 ? 'x' : 'y', \
          b.compare('a', 'A') === 0, \
          b.compare('e', 'é') === 0, \
          ac.compare('e', 'é') < 0, \
          ac.compare('a', 'A') === 0, \
          nu.compare('file2', 'file10') < 0, \
          nu.compare('a1', 'a01') === 0, \
          ip.compare('a-b', 'ab') === 0, \
          c.compare('a-b', 'ab') === 0, \
          co.sensitivity, co.numeric, typeof co.locale, \
          Intl.Collator.supportedLocalesOf(['fr', 'en']).length, \
          nf.format(1234567.891), nf.format(-1234.5), \
          fixed.format(5), money.format(1234.4), jpy.format(1234), \
          pct0.format(0.256), pct1.format(0.256), plain.format(1234.5), \
          ro.style + '/' + ro.useGrouping + '/' + ro.maximumFractionDigits, \
          typeof nf.format].join('|')",
    );
    assert_eq!(
        v.to_string(),
        "function|function|true|true|y|true|true|true|true|true|true|true|false|base|false|string|2|1,234,567.891|-1,234.5|5.00|$1,234.40|¥1,234|26%|25.6%|1234.5|decimal/true/3|function"
    );
}

#[test]
fn reflect_get_set_has_ownkeys_delete_apply_construct_define() {
    let v = eval(
        "var src = { a: 1 }; \
         var child = Object.create(src); \
         var g = Reflect.get(child, 'a'); \
         var target = { x: 1 }; \
         var setOk = Reflect.set(target, 'y', 2); \
         var readY = target.y; \
         var arr = [10, 20]; \
         Reflect.set(arr, 0, 11); \
         var hasOwn = Reflect.has(target, 'y'); \
         var hasInherited = Reflect.has(child, 'a'); \
         var hasMissing = Reflect.has(child, 'zz'); \
         var arrHasLength = Reflect.has(arr, 'length'); \
         var arrHasIndex = Reflect.has(arr, '1'); \
         var keys = Reflect.ownKeys({ k: 1 }).join(','); \
         var sym = Symbol('s'); \
         var holder = { shown: 1 }; \
         holder[sym] = 2; \
         var own = Reflect.ownKeys(holder); \
         var delTarget = { d: 1 }; \
         var delOk = Reflect.deleteProperty(delTarget, 'd'); \
         var delGone = !('d' in delTarget); \
         var sum = Reflect.apply(function (x, y) { return this.base + x + y; }, { base: 10 }, [1, 2]); \
         function Point(n) { this.n = n * 2; } \
         var pt = Reflect.construct(Point, [5]); \
         var dpTarget = {}; \
         var dpOk = Reflect.defineProperty(dpTarget, 'g', { get: function () { return 42; } }); \
         var dpData = Reflect.defineProperty(dpTarget, 'v', { value: 7 }); \
         typeof Reflect.get + '|' + g + '|' + setOk + '|' + readY + '|' + arr[0] \
           + '|' + hasOwn + '|' + hasInherited + '|' + hasMissing \
           + '|' + arrHasLength + '|' + arrHasIndex + '|' + keys \
           + '|' + own.length + '|' + (own[1] === sym) \
           + '|' + delOk + '|' + delGone + '|' + sum \
           + '|' + pt.n + '|' + (pt instanceof Point) \
           + '|' + dpOk + '|' + dpTarget.g + '|' + dpData + '|' + dpTarget.v \
           + '|' + Object.keys(Reflect).length",
    );
    assert_eq!(
        v.to_string(),
        "function|1|true|2|11|true|true|false|true|true|k|2|true|true|true|13|10|true|true|42|true|7|8"
    );
}

#[test]
fn a_member_read_does_not_hit_a_recycled_object_address() {
    // The inline cache used to key on the object's *address* and its write
    // version. A short-lived object's address is handed to the next allocation,
    // whose version is also 0, so the cache served the dead object's property —
    // two consecutive `e.name` reads in an observer callback returned the first
    // error's name. Found from `swiftforge-webapi/tests/observers.rs`; the fix is
    // `Object::uid`, a creation counter the cache keys on instead.
    let v = eval(
        "var bad = 0; \
         for (var i = 0; i < 400; i++) { \
             var o = { name: 'v' + i }; \
             if (o.name !== 'v' + i) bad = bad + 1; \
         } \
         bad",
    );
    assert_eq!(v.to_string(), "0");
}

#[test]
fn array_of_builds_from_its_arguments() {
    let v = eval(
        "var a = Array.of(1, 2, 3); \
         var one = Array.of(7); \
         var none = Array.of(); \
         var nested = Array.of('a', [1, 2], undefined); \
         typeof Array.of + '|' + a.join(',') + '|' + (a.length === 3) \
           + '|' + one.length + '|' + one[0] + '|' + none.length \
           + '|' + (one.length !== new Array(7).length) \
           + '|' + nested.length + '|' + nested[1].length \
           + '|' + (nested[2] === undefined) + '|' + Array.isArray(none)",
    );
    assert_eq!(
        v.to_string(),
        "function|1,2,3|true|1|7|0|true|3|2|true|true"
    );
}

#[test]
fn weak_map_and_set_store_by_identity() {
    let v = eval(
        "var a = {n: 1}, b = {n: 1}; \
         var wm = new WeakMap(); \
         var r = wm.set(a, 'va').set(b, 'vb'); \
         var s1 = wm.get(a) + '|' + wm.get(b) + '|' + wm.has({n: 1}) + '|' + (r === wm); \
         wm.set(a, 'wa'); \
         var s2 = wm.get(a) + '|' + wm.delete(a) + '|' + wm.delete(a) + '|' \
                  + wm.has(a) + '|' + wm.get(b); \
         var ws = new WeakSet(); \
         var r2 = ws.add(a).add(a); \
         var s3 = ws.has(a) + '|' + ws.has({n: 1}) + '|' + (r2 === ws) + '|' \
                  + ws.delete(a) + '|' + ws.has(a); \
         var wm2 = new WeakMap([[a, 1], [b, 2]]); \
         var ws2 = new WeakSet([a, b]); \
         var s4 = wm2.get(a) + '/' + wm2.get(b) + '|' + ws2.has(a) + '|' \
                  + ws2.has(b) + '|' + ws2.has({n: 1}) + '|' \
                  + (new WeakMap() === new WeakMap()); \
         var summary = s1 + ' ' + s2 + ' ' + s3 + ' ' + s4; \
         summary",
    );
    assert_eq!(
        v.to_string(),
        "va|vb|false|true wa|true|false|false|vb true|false|true|true|false \
         1/2|true|true|false|false"
    );
}

#[test]
fn typed_arrays_buffers_and_data_view() {
    let v = eval(
        "var u = new Uint8Array([300, -1, 1.7]); \
         var s1 = u.join(',') + '|' + u.length + '|' + u.byteLength \
                  + '|' + Uint8Array.BYTES_PER_ELEMENT; \
         u[0] = 256; \
         var i8 = new Int8Array([200]); \
         var f32 = new Float32Array([0.1]); \
         var cl = new Uint8ClampedArray([300, -5, 1.5, 2.5]); \
         var s2 = u[0] + '|' + i8[0] + '|' + (f32[0] === 0.10000000149011612) \
                  + '|' + cl.join(','); \
         var u16 = new Uint16Array(3); \
         u16.set([7, 8], 1); \
         var s3 = u16.join(',') + '|' + u16.subarray(1, 3).join(',') \
                  + '|' + u16.subarray(1).byteLength; \
         var buf = new ArrayBuffer(8); \
         var dv = new DataView(buf); \
         dv.setUint16(0, 4660); \
         var s4 = dv.getUint8(0) + '|' + dv.getUint16(0) + '|' + dv.getUint16(0, true) \
                  + '|' + dv.byteLength + '|' + buf.byteLength; \
         dv.setInt32(0, -2); \
         var s5 = dv.getInt32(0) + '|' + ArrayBuffer.isView(dv) + '|' \
                  + ArrayBuffer.isView(buf); \
         dv.setFloat64(0, 1.5); \
         var s6 = dv.getFloat64(0) + '|' + buf.slice(1, 3).byteLength; \
         var s7 = new Uint8Array(buf).join(','); \
         var summary = [s1, s2, s3, s4, s5, s6, s7].join(' '); \
         summary",
    );
    assert_eq!(
        v.to_string(),
        "44,255,1|3|3|1 0|-56|true|255,0,2,2 0,7,8|7,8|4 18|4660|13330|8|8 \
         -2|true|false 1.5|2 63,248,0,0,0,0,0,0"
    );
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


#[test]
fn intl_date_time_format() {
    let v = eval(
        "var d = new Date(Date.UTC(2023, 11, 25, 9, 30, 0)); \
         var en = new Intl.DateTimeFormat('en-US'); \
         var enFull = new Intl.DateTimeFormat('en-US', { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' }); \
         var fr = new Intl.DateTimeFormat('fr-FR'); \
         var frFull = new Intl.DateTimeFormat('fr-FR', { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' }); \
         var time = new Intl.DateTimeFormat('en-US', { hour: 'numeric', minute: '2-digit', second: '2-digit' }); \
         var dt = new Intl.DateTimeFormat('en-US', { year: 'numeric', month: '2-digit', day: '2-digit', hour: 'numeric', minute: '2-digit' }); \
         var h24 = new Intl.DateTimeFormat('fr-FR', { hour: 'numeric', minute: '2-digit' }); \
         var short = new Intl.DateTimeFormat('en-US', { year: 'numeric', month: 'short', day: 'numeric' }); \
         var ps = short.formatToParts(d); \
         var ro = new Intl.DateTimeFormat('fr-FR', { month: 'long' }).resolvedOptions(); \
         var err = 'none'; \
         try { en.format(new Date(NaN)); } catch (e) { err = 'threw'; } \
         [typeof Intl.DateTimeFormat, en.format(d), enFull.format(d), fr.format(d), frFull.format(d), \
          time.format(d), dt.format(d), h24.format(d), ps.length, ps[0].type + ':' + ps[0].value, \
          ps[2].value, ro.locale + '/' + ro.month + '/' + ro.timeZone + '/' + ro.hour12, err].join('|')",
    );
    assert_eq!(
        v.to_string(),
        "function|12/25/2023|Monday, December 25, 2023|25/12/2023|lundi 25 décembre 2023|9:30:00 AM|12/25/2023, 9:30 AM|9:30|5|month:Dec|25|fr-FR/long/UTC/undefined|threw"
    );
}

#[test]
fn intl_date_time_format_supported_locales_and_current_time() {
    // Two paths the formatting test above does not touch: the shared
    // `supportedLocalesOf`, and `format()` reading the clock when no argument
    // is given (`format(undefined)` takes the same branch).
    let v = eval(
        "var en = new Intl.DateTimeFormat('en-US'); \
         var shape = /^\\d{1,2}\\/\\d{1,2}\\/\\d{4}$/; \
         [Intl.DateTimeFormat.supportedLocalesOf(['fr-FR', 'en-GB']).join(','), \
          Intl.DateTimeFormat.supportedLocalesOf().length, \
          typeof Intl.DateTimeFormat.supportedLocalesOf, \
          shape.test(en.format()), shape.test(en.format(undefined)), \
          en.format() === en.format(new Date())].join('|')",
    );
    assert_eq!(v.to_string(), "fr-FR,en-GB|0|function|true|true|true");
}

#[test]
fn intl_date_time_styles() {
    let v = eval(
        "var d = new Date(Date.UTC(2023, 11, 25, 9, 30, 0)); \
         var f = function (locale, opts) { return new Intl.DateTimeFormat(locale, opts).format(d); }; \
         var ro = new Intl.DateTimeFormat('en-US', { timeStyle: 'long' }).resolvedOptions(); \
         var err = 'none'; \
         try { new Intl.DateTimeFormat('en-US', { dateStyle: 'tiny' }); } catch (e) { err = 'threw'; } \
         [f('en-US', { dateStyle: 'full' }), f('en-US', { dateStyle: 'long' }), \
          f('en-US', { dateStyle: 'medium' }), f('en-US', { dateStyle: 'short' }), \
          f('fr-FR', { dateStyle: 'full' }), f('fr-FR', { dateStyle: 'long' }), \
          f('fr-FR', { dateStyle: 'short' }), \
          f('en-US', { timeStyle: 'short' }), f('en-US', { timeStyle: 'medium' }), \
          f('en-US', { timeStyle: 'full' }), f('fr-FR', { timeStyle: 'short' }), \
          f('fr-FR', { timeStyle: 'long' }), \
          f('en-US', { dateStyle: 'medium', timeStyle: 'short' }), \
          f('fr-FR', { dateStyle: 'long', timeStyle: 'short' }), \
          ro.dateStyle + '/' + ro.timeStyle + '/' + ro.year + '/' + ro.hour12, err].join('|')",
    );
    assert_eq!(
        v.to_string(),
        "Monday, December 25, 2023|December 25, 2023|Dec 25, 2023|12/25/23|lundi 25 décembre 2023|25 décembre 2023|25/12/2023|9:30 AM|9:30:00 AM|9:30:00 AM UTC|09:30|09:30:00 UTC|Dec 25, 2023, 9:30 AM|25 décembre 2023 09:30|undefined/long/undefined/true|threw"
    );
}

#[test]
fn eval_runs_source_in_the_caller_scope() {
    let v = eval(
        "var x = 1; \
         var direct = eval('x + 2'); \
         eval('var y = 40'); \
         eval('let z = 1'); \
         var shadowed = 'outer'; \
         eval('let shadowed = \"inner\";'); \
         var helper = function () { var local = 5; return eval('local * 2'); }; \
         function fromBlock() { { let inner = 1; eval('var blockVar = 7'); } return typeof blockVar + ':' + blockVar; } \
         function nested() { function inner() { { let inner2 = 1; eval('var innerVar = 2'); } } inner(); return typeof innerVar; } \
         function fromArrow() { var f = () => { { let t = 1; eval('var arrowVar = 5'); } return typeof arrowVar + ':' + arrowVar; }; var seen = f(); return seen + '/' + typeof arrowVar; } \
         var indirect = (function () { var hidden = 7; var e = eval; return e('typeof hidden'); })(); \
         var seq = eval('1; 2; 3'); \
         var passthrough = eval(42); \
         var err = 'none'; \
         try { eval('var ='); } catch (e) { err = 'threw'; } \
         [direct, y, helper(), indirect, seq, passthrough, typeof eval(), typeof eval('var q = 1'), \
          typeof z, shadowed, eval('let w = 3; w * 2'), fromBlock(), nested(), typeof blockVar, \
          fromArrow(), err, typeof eval].join('|')",
    );
    assert_eq!(
        v.to_string(),
        "3|40|10|undefined|3|42|undefined|undefined|undefined|outer|6|number:7|undefined|undefined|number:5/undefined|threw|function"
    );
}


#[test]
fn eval_in_a_module_top_level_stays_in_the_module() {
    // A module body is a `var` frame of its own: an `eval` at its top level
    // must not hoist into the global scope. The module reads its own binding
    // (`number:3`) while the entry, which runs in the global scope, does not
    // see it (`undefined`).
    let v = eval_with_modules(
        "var summary = 'pending'; \
         import('m').then(function (m) { summary = m.seen + '/' + typeof moduleVar; }); \
         summary",
        &[(
            "m",
            "eval('var moduleVar = 3'); export const seen = typeof moduleVar + ':' + moduleVar;",
        )],
    );
    assert_eq!(v.to_string(), "number:3/undefined");
}

#[test]
fn documented_regex_limits_match_the_engine() {
    assert_eq!(eval("/(a)\\1/.test('aa')").to_string(), "false");
    assert_eq!(eval("/\\p{L}/u.test('a')").to_string(), "false");
    // Lazy quantifiers (`*?`, `+?`, `{n,m}?`) backtrack from their minimum, as
    // the spec says: a lexer's `/[^]*?(?=\{\{)/` (jison, Handlebars) only
    // stops at the next `{{` because the repetition is lazy. `\xHH`/`\uHHHH`
    // escapes are characters, in literals and in classes (and as range ends).
    assert_eq!(eval("'<a><b>'.match(/<.+?>/)[0]").to_string(), "<a>");
    // …so a lazy piece inside a group serves the rest of *its own* group and
    // stops there: `(a+?)b` answers the shortest `a…b` window, not the leftmost
    // longest one a browser would grow the group to.
    assert_eq!(eval("String('aab'.match(/(a+?)b/)[0])").to_string(), "ab");
    assert_eq!(
        eval("'\\x41\\u0042' + '|' + /[\\x00-\\x1f]/.test(String.fromCharCode(9))").to_string(),
        "AB|true"
    );
    // The limit that remains: a lazy repetition expands inside its own group,
    // but the group is not re-entered when the rest of the pattern fails after
    // it, so a lazy group followed by `$` does not grow to fit.
    assert_eq!(
        eval("String('abc'.match(/^([\\s\\S]+?)$/))").to_string(),
        "null"
    );
    assert_eq!(eval("String(/(?=(a))/.exec('a')[1])").to_string(), "undefined");
    assert_eq!(
        eval("var re = /a.b/s; String(re.test('a' + String.fromCharCode(10) + 'b'))").to_string(),
        "false"
    );
    assert_eq!(
        eval("var r = /./g; r.lastIndex = 2; var m = r.exec('a\u{1F600}b'); String(m.index) + '/' + String(r.lastIndex)")
            .to_string(),
        "1/3"
    );
    assert_eq!(
        eval("typeof 'a1b'.match(/\\d/g)[0] + '|' + 'a1b'.split(/(\\d)/).length").to_string(),
        "string|2"
    );
    // A literal and a constructed regex both print `/source/flags`.
    assert_eq!(
        eval("String(/a<b>/g.toString()) + '|' + String(/a/g) + '|' + String(new RegExp('x', 'i'))")
            .to_string(),
        "/a<b>/g|/a/g|/x/i"
    );
}

#[test]
fn documented_date_limits_match_the_engine() {
    assert_eq!(eval("String(new Date(0).getTimezoneOffset())").to_string(), "0");
    assert_eq!(
        eval("String(new Date(0).getHours() === new Date(0).getUTCHours())").to_string(),
        "true"
    );
    assert_eq!(
        eval("var d = new Date(0); d.toString()").to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT"
    );
    assert_eq!(
        eval("var d = new Date(0); String(d.toLocaleString())").to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT"
    );
    // Every implicit conversion asks the object: `String`, `+`, a template
    // and `join` all give the same UTC string (JS `ToPrimitive`).
    assert_eq!(
        eval(
            "let d = new Date(0); \
             String(d) + '|' + ('' + d) + '|' + `${d}` + '|' + [d].join()"
        )
        .to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT|Thu, 01 Jan 1970 00:00:00 GMT|Thu, 01 Jan 1970 00:00:00 GMT|Thu, 01 Jan 1970 00:00:00 GMT"
    );
    assert_eq!(
        eval("var d = new Date('nope'); d.toISOString() + '|' + d.toUTCString() + '|' + d.toString() + '|' + d.toLocaleString()")
            .to_string(),
        "Invalid Date|Invalid Date|Invalid Date|Invalid Date"
    );
}

#[test]
fn documented_reflect_and_proxy_limits_match_the_engine() {
    assert_eq!(eval("Reflect.get({ a: 1 }, 'a', { a: 2 })").to_string(), "1");
    assert_eq!(
        eval("var o = Object.freeze({ a: 1 }); Reflect.set(o, 'a', 9) + '|' + o.a").to_string(),
        "true|1"
    );
    assert_eq!(
        eval("var o2 = {}; Object.defineProperty(o2, 'a', { value: 1, configurable: false }); String(Reflect.deleteProperty(o2, 'a')) + '|' + String('a' in o2)")
            .to_string(),
        "true|false"
    );
    assert_eq!(
        eval("Reflect.defineProperty(Object.freeze({}), 'b', { value: 2 })").to_string(),
        "true"
    );
    assert_eq!(eval("Reflect.ownKeys([1]).join(',')").to_string(), "0");
    assert_eq!(eval("typeof Proxy.revocable").to_string(), "undefined");
    assert_eq!(
        eval("var log = []; var p = new Proxy({}, { defineProperty: function () { log.push('trap') } }); Object.defineProperty(p, 'a', { value: 1 }); String(log.length) + '|' + String(p.a)")
            .to_string(),
        "0|undefined"
    );
    assert_eq!(eval("typeof new Proxy(function () {}, {})").to_string(), "object");
    assert_eq!(
        eval("var q = new Proxy({}, { ownKeys: function () { return ['a', 'b'] } }); Object.keys(q).join(',')")
            .to_string(),
        "a,b"
    );
    assert_eq!(
        eval("var t = { x: 1 }; var r = new Proxy(t, { getOwnPropertyDescriptor: function () { return { value: 9, configurable: true } } }); var d = Object.getOwnPropertyDescriptor(r, 'x'); String(d && d.value) + '|' + String(r.x)")
            .to_string(),
        "undefined|1"
    );
}

#[test]
fn documented_typed_array_limits_match_the_engine() {
    assert_eq!(
        eval("var b = new ArrayBuffer(2); var u = new Uint8Array(b); u[0] = 7; String(new Uint8Array(b)[0])")
            .to_string(),
        "0"
    );
    assert_eq!(
        eval("var b2 = new ArrayBuffer(2); var u2 = new Uint8Array(b2); String(u2.buffer)").to_string(),
        "undefined"
    );
    assert_eq!(
        eval("var b3 = new ArrayBuffer(4); String(new Uint8Array(b3, 1, 2).length)").to_string(),
        "4"
    );
    assert_eq!(
        eval("var dv = new DataView(new ArrayBuffer(2)); try { dv.getUint8(2); 'no-throw' } catch (e) { e.name }")
            .to_string(),
        "RangeError"
    );
    assert_eq!(
        eval("Array.isArray(new Uint8Array([1, 2, 3]).slice(1)) + '|' + new Uint8Array([1, 2, 3]).slice(1).join(',')")
            .to_string(),
        "true|2,3"
    );
    assert_eq!(
        eval("var b4 = new ArrayBuffer(4); new DataView(b4).setFloat32(0, 1.5, true); String(new Float32Array(b4)[0])")
            .to_string(),
        "1.5"
    );
}

#[test]
fn documented_intl_limits_match_the_engine() {
    assert_eq!(
        eval("['B', 'a', 'b'].sort(new Intl.Collator('de').compare).join(',')").to_string(),
        "B,a,b"
    );
    assert_eq!(
        eval("String(new Intl.Collator('en', { sensitivity: 'base' }).compare('é', 'e'))").to_string(),
        "0"
    );
    assert_eq!(
        eval("String(new Intl.Collator('en', { sensitivity: 'base' }).compare('ø', 'o'))").to_string(),
        "0"
    );
    assert_eq!(eval("String(new Intl.Collator('en').compare('é', 'e'))").to_string(), "1");
    assert_eq!(
        eval("String(new Intl.Collator('en', { ignorePunctuation: true }).compare('a-b', 'ab')) + '|' + String(new Intl.Collator('en', { ignorePunctuation: true }).compare('a—b', 'ab'))")
            .to_string(),
        "0|1"
    );
    assert_eq!(
        eval("String(new Intl.Collator('en', { caseFirst: 'upper' }).compare('a', 'B')) + '|' + String(new Intl.Collator('en').compare('a', 'B'))")
            .to_string(),
        "1|1"
    );
    assert_eq!(eval("new Intl.NumberFormat('de-DE').format(1234.5)").to_string(), "1,234.5");
    assert_eq!(
        eval("new Intl.NumberFormat('en', { style: 'currency', currency: 'CHF' }).format(1)").to_string(),
        "CHF 1.00"
    );
    assert_eq!(
        eval("new Intl.NumberFormat('en', { style: 'currency', currency: 'JPY' }).format(1234.5)").to_string(),
        "¥1,234"
    );
    assert_eq!(eval("typeof new Intl.NumberFormat('en').formatToParts").to_string(), "undefined");
    assert_eq!(
        eval("var f = new Intl.NumberFormat('en', { maximumFractionDigits: 0 }); f.format(2.5) + '|' + f.format(3.5)")
            .to_string(),
        "2|4"
    );
    // The zone is reported and applied; the limit is the rule's age: the
    // current United States rule is used for every year, so a 2006 date in the
    // window before that year's April start already prints daylight time.
    assert_eq!(
        eval("new Intl.DateTimeFormat('en', { timeZone: 'America/New_York' }).resolvedOptions().timeZone")
            .to_string(),
        "America/New_York"
    );
    assert_eq!(
        eval("new Intl.DateTimeFormat('en', { hour: 'numeric', minute: 'numeric', timeZone: 'America/New_York' }).format(new Date(Date.UTC(2020, 0, 1, 9, 30)))")
            .to_string(),
        "4:30 AM"
    );
    assert_eq!(
        eval("new Intl.DateTimeFormat('en', { hour: 'numeric', minute: '2-digit', hour12: false, timeZone: 'America/New_York' }).format(new Date(Date.UTC(2006, 2, 20, 12, 0)))")
            .to_string(),
        "8:00"
    );
    assert_eq!(
        eval("var x = new Intl.DateTimeFormat('en', { year: 'numeric', dateStyle: 'short' }).format(new Date(0)); var y = new Intl.DateTimeFormat('en', { dateStyle: 'short' }).format(new Date(0)); String(x === y)")
            .to_string(),
        "true"
    );
    assert_eq!(
        eval("new Intl.DateTimeFormat('en', { month: 'narrow' }).format(new Date(Date.UTC(2020, 0, 1)))")
            .to_string(),
        "J"
    );
    assert_eq!(
        eval("new Intl.DateTimeFormat('fr', { dateStyle: 'short', timeStyle: 'short' }).format(new Date(0))")
            .to_string(),
        "01/01/1970 00:00"
    );
    assert_eq!(eval("new Intl.DateTimeFormat('de-DE').resolvedOptions().locale").to_string(), "de-DE");
}

#[test]
fn documented_eval_limits_match_the_engine() {
    assert_eq!(
        eval("(function () { 'use strict'; try { undeclared_probe = 1; return 'no-throw'; } catch (e) { return e.name; } })() + '|' + (function () { try { undeclared_probe2 = 1; return 'no-throw'; } catch (e) { return e.name; } })()")
            .to_string(),
        "no-throw|no-throw"
    );
    assert_eq!(
        eval("(function () { 'use strict'; function f() { return this === undefined; } return String(f()); })()")
            .to_string(),
        "true"
    );
}

/// The generic `[object Class]` answer only stands in when no prototype in the
/// chain defines `toString` (the `member_object` fallback).
#[test]
fn a_prototype_to_string_wins_over_the_generic_fallback() {
    assert_eq!(eval("({}).toString()").to_string(), "[object Object]");
    assert_eq!(eval("[1, 2].toString()").to_string(), "1,2");
    assert_eq!(
        eval("[1, 2].join(undefined) + '|' + [1, 2].join(null) + '|' + [1, 2].join('')").to_string(),
        "1,2|1null2|12"
    );
    assert_eq!(eval("new Map().toString()").to_string(), "[object Map]");
    assert_eq!(
        eval("function C() {} C.prototype.toString = function () { return 'custom' }; new C().toString()")
            .to_string(),
        "custom"
    );
}

/// `ToPrimitive` has two hints: `+` asks with the default one (`valueOf`
/// first) and `String(x)` with the string one (`toString` first). An object
/// that defines both pins which one each path consults, and a `valueOf` that
/// answers an object does not end the conversion.
#[test]
fn to_primitive_asks_value_of_for_the_default_hint_and_to_string_for_the_string_hint() {
    assert_eq!(eval("'' + { valueOf() { return 7; } }").to_string(), "7");
    assert_eq!(
        eval("String({ toString() { return 'custom'; } })").to_string(),
        "custom"
    );
    assert_eq!(
        eval(
            "let o = { toString() { return 'T'; }, valueOf() { return 7; } }; \
             String(o) + '|' + ('' + o)"
        )
        .to_string(),
        "T|7"
    );
    assert_eq!(
        eval("String({ valueOf() { return {}; }, toString() { return 'S'; } })").to_string(),
        "S"
    );
}

/// The three string sinks that used to bypass `ToPrimitive` now ask the object:
/// a computed property key (`o[date]`, `in`, `delete`, `Object.hasOwn`,
/// `Reflect.has`), `String.prototype.concat` and the default `sort`
/// comparator. `[10, 9, 1].sort()` stays lexicographic, so the comparator
/// stringifies rather than numeralises.
#[test]
fn property_keys_concat_and_sort_ask_the_object_for_its_string() {
    assert_eq!(
        eval("let d = new Date(0); let o = {}; o[d] = 5; Object.keys(o)[0] + '|' + String(o[new Date(0)])")
        .to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT|5"
    );
    assert_eq!(
        eval("let d = new Date(0); let o = { [d]: 1 }; String(d in { 'Thu, 01 Jan 1970 00:00:00 GMT': 1 }) + '|' + String(Object.hasOwn(o, d)) + '|' + String(Reflect.has(o, new Date(0))) + '|' + String(o.hasOwnProperty(d))")
        .to_string(),
        "true|true|true|true"
    );
    assert_eq!(
        eval("let o = {}; let d = new Date(0); o[d] = 1; delete o[d]; Object.keys(o).length").to_string(),
        "0"
    );
    assert_eq!(
        eval("'x'.concat(new Date(0))").to_string(),
        "xThu, 01 Jan 1970 00:00:00 GMT"
    );
    assert_eq!(
        eval("[{ toString() { return 'b'; } }, { toString() { return 'a'; } }].sort().map(function (x) { return x.toString(); }).join(',')")
        .to_string(),
        "a,b"
    );
    assert_eq!(eval("[10, 9, 1].sort().join(',')").to_string(), "1,10,9");
    assert_eq!(
        eval("Object.keys(Object.fromEntries([[new Date(0), 1]]))[0]").to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT"
    );
    assert_eq!(
        eval("Object.keys(Object.defineProperty({}, new Date(0), { value: 1 }))[0]").to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT"
    );
    // The conversion runs user code, which may touch the very object being
    // keyed, joined or sorted: nothing may be borrowed across that call.
    assert_eq!(
        eval("let o = { toString() { o.x = 1; return 'k'; } }; let t = {}; t[o] = 1; Object.keys(t)[0] + '|' + o.x").to_string(),
        "k|1"
    );
    assert_eq!(
        eval("let o = { toString() { o.x = 1; return 'v'; } }; ''.concat(o) + '|' + o.x").to_string(),
        "v|1"
    );
    assert_eq!(
        eval("let a = [{ toString() { a.push('z'); return 'b'; } }, { toString() { return 'a'; } }]; a.sort().map(function (x) { return x.toString(); }).join(',')").to_string(),
        "a,b"
    );
    // A generator body builds its object literal through its own helper.
    assert_eq!(
        eval("function* g() { let o = { [new Date(0)]: 1 }; return Object.keys(o)[0]; } g().next().value")
            .to_string(),
        "Thu, 01 Jan 1970 00:00:00 GMT"
    );
}

#[test]
fn boxed_primitives_answer_their_value_of() {
    // `new` fills the object with the primitive it boxes; the prototype's
    // valueOf/toString hand it back, so a wrapper converts like its primitive.
    assert_eq!(eval("new Number(2) + 1").to_string(), "3");
    assert_eq!(eval("new Number(2) * 3").to_string(), "6");
    assert_eq!(eval("'' + new Number(2)").to_string(), "2");
    assert_eq!(
        eval("Number(new Number(2)) + Number(new String('3')) + Number(new Boolean(true))").to_string(),
        "6"
    );
    assert_eq!(
        eval("String(new Boolean(true)) + '|' + String(new Number(5)) + '|' + String(new String('x'))").to_string(),
        "true|5|x"
    );
    assert_eq!(
        eval("new Number(255).toString(16) + '|' + (new Number(2).valueOf() + 1)").to_string(),
        "ff|3"
    );
    // Operators unbox before reading a number; `===` and two objects compared
    // with `==` stay identity.
    assert_eq!(
        eval("typeof new Number(2) + '|' + String(-new Number(3)) + '|' + String(~new Number(2)) + '|' + String(new Number(2) == 2) + '|' + String(new Number(2) < 3) + '|' + String(new Number(2) === 2) + '|' + String(new Number(2) == new Number(2))").to_string(),
        "object|-3|-3|true|true|false|false"
    );
    assert_eq!(eval("let n = new Number(2); n *= 3; n + 0").to_string(), "6");
    // The generator interpreter has its own operator continuations.
    assert_eq!(
        eval("function* g() { yield -new Number(2); return new Number(2) * 3; } let i = g(); i.next().value + '|' + i.next().value").to_string(),
        "-2|6"
    );
    // A wrapper is still an object where the language asks for one.
    assert_eq!(
        eval("String(new Number(2) instanceof Number) + '|' + String(Object.getPrototypeOf(new Number(2)) === Number.prototype)").to_string(),
        "true|true"
    );
    assert_eq!(
        eval("let t = {}; t[new String('k')] = 1; t.k + '|' + String(new Number(0) ? 'truthy' : 'falsy')").to_string(),
        "1|truthy"
    );
    // `++`/`--` go through `ToNumber(ToPrimitive(x))` too.
    assert_eq!(
        eval("let n = new Number(2); String(n++) + '|' + String(n) + '|' + String(++n)").to_string(),
        "2|3|4"
    );
    // An alias and `Reflect.construct` see the same constructor, and a plain
    // call leaves its receiver alone.
    assert_eq!(eval("let N = Number; new N(2) + 1").to_string(), "3");
    assert_eq!(eval("Reflect.construct(Number, [2]) + 1").to_string(), "3");
    assert_eq!(
        eval("let o = {}; let r = Number.call(o, 2); r + '|' + String(o * 3) + '|' + String(o instanceof Number)").to_string(),
        "2|NaN|false"
    );
    // The methods also read a primitive receiver, and refuse a mismatched one.
    assert_eq!(
        eval("Number.prototype.valueOf.call(7) + '|' + String.prototype.toString.call('ab') + '|' + Boolean.prototype.valueOf.call(false)").to_string(),
        "7|ab|false"
    );
    assert_eq!(
        eval("try { Number.prototype.valueOf.call('x') } catch (e) { e.message }").to_string(),
        "Number.prototype method called on an incompatible receiver"
    );
}

/// The wrapper is unboxed by `+`, `Number()`, `String()` and the other
/// operators, not by every operation that could read it.
/// Unboxing is keyed on the wrapper slot, so an operator sees every other
/// object exactly as it did before wrappers existed.
#[test]
fn unboxing_only_touches_wrapper_objects() {
    assert_eq!(eval("({}) + 1").to_string(), "[object Object]1");
    assert_eq!(
        eval("String(({}) * 2) + '|' + String(({}) < 2) + '|' + String(({}) == 1)").to_string(),
        "NaN|false|false"
    );
    // An operator converts an object operand with `ToPrimitive` (number hint),
    // as JS does: `[5] * 2` is `10` and a `Date` answers `valueOf`.
    assert_eq!(eval("String([5] * 2) + '|' + ([5] + 1)").to_string(), "10|51");
    assert_eq!(eval("String(new Date(0) - 0)").to_string(), "0");
    // A plain object's own `valueOf` is consulted, and a number object unboxes.
    assert_eq!(
        eval("class A { valueOf() { return 2; } } String(new A() * 3)").to_string(),
        "6"
    );
    // Svelte keeps component dirty bits in an array and tests them with `&`.
    assert_eq!(eval("String(2 & [-1]) + '|' + String(16 & [-1])").to_string(), "2|16");
    // A proxy of a wrapper copies the class but not the box, so `ToPrimitive`
    // reaches `Number.prototype.valueOf` with an incompatible receiver and
    // throws, as in Node.
    assert!(std::panic::catch_unwind(|| eval("new Proxy(new Number(2), {}) * 3")).is_err());
}

/// A method has a name but no self-binding: `{ c() { return c } }` and a class
/// method see the enclosing `c`, as in JS. Binding the method name in a scope
/// of its own made Svelte's minified fragment read its module function `c`
/// instead of its own `let c` node, so its todo list never rendered.
#[test]
fn method_name_does_not_shadow_an_outer_binding() {
    assert_eq!(eval("let c = 3; let o = { c() { return c } }; String(o.c())").to_string(), "3");
    assert_eq!(
        eval("let v = 7; class A { v() { return v } } String(new A().v())").to_string(),
        "7"
    );
    // The method still carries its own name, and a named function expression
    // still binds its name for recursion.
    assert_eq!(eval("let c = 3; let o = { c() {} }; o.c.name").to_string(), "c");
    assert_eq!(
        eval("let f = function g(n) { return n ? g(n - 1) : 'done' }; String(f(3))").to_string(),
        "done"
    );
}

#[test]
fn documented_boxed_primitive_limits_match_the_engine() {
    assert_eq!(eval("JSON.stringify(new Number(2))").to_string(), "{}");
    assert_eq!(eval("JSON.stringify(new String('x'))").to_string(), "{}");
    assert_eq!(eval("typeof new String('ab').length").to_string(), "undefined");
    assert_eq!(eval("typeof new Number(1.5).toFixed").to_string(), "undefined");

}

/// `Object.prototype.toString` names its receiver, whether or not it is an
/// object — the tag used to be captured from the object the lookup started on,
/// which made `.call(x)` answer `[object Object]` for every `x`.
#[test]
fn object_prototype_to_string_reports_the_receiver_class() {
    assert_eq!(
        eval("let t = Object.prototype.toString; t.call(new Number(2)) + '|' + t.call(new String('x')) + '|' + t.call(new Boolean(true)) + '|' + t.call(new Date(0)) + '|' + t.call([1, 2]) + '|' + t.call({}) + '|' + t.call(function () {})").to_string(),
        "[object Number]|[object String]|[object Boolean]|[object Date]|[object Array]|[object Object]|[object Function]"
    );
    assert_eq!(
        eval("let t = Object.prototype.toString; t.call(2) + '|' + t.call('s') + '|' + t.call(true) + '|' + t.call(null) + '|' + t.call(undefined) + '|' + t.call(Symbol('s'))").to_string(),
        "[object Number]|[object String]|[object Boolean]|[object Null]|[object Undefined]|[object Symbol]"
    );
    assert_eq!(
        eval("let t = Object.prototype.toString; t.call(new Map()) + '|' + t.call(new Set()) + '|' + t.call(new Uint8Array(2)) + '|' + t.call(new Proxy({}, {})) + '|' + t.call(Object.create(null)) + '|' + String(t())").to_string(),
        "[object Map]|[object Set]|[object Uint8Array]|[object Object]|[object Object]|[object Undefined]"
    );
    // A method reached without `.call` still tags the receiver it ran on.
    assert_eq!(
        eval("({}).toString() + '|' + [1].toString() + '|' + new Date(0).toString()").to_string(),
        "[object Object]|1|Thu, 01 Jan 1970 00:00:00 GMT"
    );
    // Limits: `Symbol.toStringTag` is not consulted.
    assert_eq!(
        eval("Object.prototype.toString.call({ [Symbol.toStringTag]: 'X' })").to_string(),
        "[object Object]"
    );
}

/// A regex literal and a constructed regex are the same kind of object, and
/// every error kind is an `Error`: one class each, so the tag agrees with the
/// prototype chain and `instanceof`.
#[test]
fn regexp_and_error_objects_carry_their_class() {
    assert_eq!(
        eval("let t = Object.prototype.toString; t.call(/x/g) + '|' + t.call(new RegExp('a')) + '|' + t.call(new Error('boom')) + '|' + t.call(new TypeError('t'))").to_string(),
        "[object RegExp]|[object RegExp]|[object Error]|[object Error]"
    );
    assert_eq!(
        eval("let re = /x/; String(re instanceof RegExp) + '|' + String(Object.getPrototypeOf(re) === RegExp.prototype) + '|' + String(new RegExp('a') instanceof RegExp) + '|' + String(/a/i.test('A')) + '|' + /x/g.toString()").to_string(),
        "true|true|true|true|/x/g"
    );
    // `Error.prototype.toString` is `Name: message`, one method for every kind.
    assert_eq!(
        eval("String(new Error('boom')) + '|' + new Error('boom').toString() + '|' + String(new Error()) + '|' + String(new TypeError('t')) + '|' + String(new RangeError('r'))").to_string(),
        "Error: boom|Error: boom|Error|TypeError: t|RangeError: r"
    );
    assert_eq!(
        eval("let e = new Error('a'); e.name = 'Custom'; let f = new Error('b'); f.message = ''; String(e) + '|' + String(f)").to_string(),
        "Custom: a|Error"
    );
    // Every subclass has its own prototype, inheriting from `Error.prototype`.
    assert_eq!(
        eval("String(new TypeError('t') instanceof TypeError) + '|' + String(new TypeError('t') instanceof Error) + '|' + String(new Error('e') instanceof TypeError) + '|' + String(new TypeError('t') instanceof RangeError)").to_string(),
        "true|true|false|false"
    );
    assert_eq!(
        eval("String(Object.getPrototypeOf(new TypeError('t')) === TypeError.prototype) + '|' + String(Object.getPrototypeOf(TypeError.prototype) === Error.prototype) + '|' + String(TypeError.prototype instanceof Error) + '|' + String(Object.getPrototypeOf(new Error('e')) === Error.prototype) + '|' + TypeError.prototype.name + '|' + Error.prototype.name").to_string(),
        "true|true|true|true|TypeError|Error"
    );
    // The class is stamped where regexes are built, not on every write: the
    // marker alone no longer renames an object.
    assert_eq!(
        eval("let t = Object.prototype.toString; let o = {}; o.__isRegExp = true; t.call(o) + '|' + String(o instanceof RegExp)").to_string(),
        "[object Object]|false"
    );
    // An error thrown by the engine gets its kind's prototype from the global
    // constructor, like a constructed one.
    assert_eq!(
        eval("let t = Object.prototype.toString; try { let f = {}; f() } catch (e) { t.call(e) + '|' + e.name + '|' + String(e instanceof Error) + '|' + String(e instanceof TypeError) + '|' + String(Object.getPrototypeOf(e) === TypeError.prototype) + '|' + String(new Error('e') instanceof TypeError) }").to_string(),
        "[object Error]|TypeError|true|true|true|false"
    );
    assert_eq!(
        eval("try { let d = new DataView(new ArrayBuffer(1)); d.getInt8(5) } catch (e) { e.name + '|' + String(e instanceof RangeError) + '|' + String(e instanceof Error) + '|' + String(e instanceof TypeError) }").to_string(),
        "RangeError|true|true|false"
    );
}

/// Every `eval` builds its own interpreter, so a constructor's prototype table
/// must belong to the interpreter that created it. Keyed by address alone, an
/// entry outlived its interpreter and a constructor allocated at the same
/// address could read a dead one's prototype — the intermittent failure this
/// pins (a new interpreter sweeps the previous ones' tables).
#[test]
fn a_new_interpreter_does_not_inherit_a_dead_ones_prototypes() {
    for _ in 0..40 {
        assert_eq!(
            eval("var u = new Uint32Array(2); var a = new Array(1); \
                  [Object.getPrototypeOf(u) === Uint32Array.prototype, \
                   u instanceof Uint32Array, \
                   Object.getPrototypeOf(a) === Array.prototype, \
                   typeof u.slice, \
                   String(new TypeError('t') instanceof TypeError)].join('|')")
                .to_string(),
            "true|true|true|function|true"
        );
    }
}

/// `a?.b?.(x)` is still a method call: `a` must be `this`. A direct call was
/// always right; the optional form used to drop the receiver, which made
/// `el?.addEventListener?.(…)` a silent no-op.
#[test]
fn optional_call_keeps_its_receiver() {
    let v = eval(
        "let obj = { n: 3, double: function(){ return this.n * 2; }, gone: undefined }; \
         let a = obj.double?.(); \
         let b = obj.gone?.(); \
         String(a) + '|' + String(b)",
    );
    assert_eq!(v.to_string(), "6|undefined");
}

/// A `set` function from `Object.defineProperty` runs on assignment, with the
/// object as `this`, and the `get` half answers the read.
#[test]
fn accessor_setter_runs_on_assignment() {
    let v = eval(
        "let seen = [], o = {}; \
         Object.defineProperty(o, 'x', { \
             get: function(){ return this._v; }, \
             set: function(v){ seen.push(v); this._v = v * 2; } \
         }); \
         o.x = 3; \
         seen.join(',') + '|' + o.x",
    );
    assert_eq!(v.to_string(), "3|6");
}

/// The same setter is found through the prototype chain, as a class accessor
/// is: an own data property must not shadow it.
#[test]
fn accessor_setter_is_found_on_the_prototype() {
    let v = eval(
        "function P(){} \
         Object.defineProperty(P.prototype, 'x', { set: function(v){ this._v = v + 1; } }); \
         let o = new P(); \
         o.x = 4; \
         String(o._v) + '|' + String(o.hasOwnProperty('x'))",
    );
    assert_eq!(v.to_string(), "5|false");
}

/// A descriptor reports both halves of an accessor.
#[test]
fn property_descriptor_reports_the_setter() {
    let v = eval(
        "let o = {}; \
         Object.defineProperty(o, 'x', { get: function(){ return 1; }, set: function(v){} }); \
         let d = Object.getOwnPropertyDescriptor(o, 'x'); \
         typeof d.get + '|' + typeof d.set",
    );
    assert_eq!(v.to_string(), "function|function");
}

#[test]
fn a_subclass_of_error_keeps_its_message_and_stack() {
    // Angular's `RuntimeError extends Error` passes the text to `super()` and
    // keeps a `code` of its own. `super(...)` desugars to a call with the
    // derived instance as `this`, so the parent constructor must put
    // `message`/`stack` there; otherwise only `code` survives and a logged
    // error reads `{ code: 204 }` with no text.
    let v = eval(
        "class RuntimeError extends Error { constructor(code, message){ super('NG' + code + ': ' + message); this.code = code; } } let e = new RuntimeError(204, 'no provider'); [e.message, e.code, typeof e.stack, e instanceof Error, e instanceof RuntimeError, e.name].join('|')",
    );
    assert_eq!(
        v.to_string(),
        "NG204: no provider|204|string|true|true|Error"
    );
}

#[test]
fn an_escaped_identifier_is_the_same_name_as_the_plain_one() {
    // Minified bundles spell `ɵprov` as `\\u0275prov`, and Angular looks a
    // class's metadata up by the plain name. Before the escapted name was
    // decoded, `sd.\\u0275prov` and `sd.ɵprov` were two different properties, so
    // every Angular class looked "undecorated" and DI threw NG0204.
    let v = eval(
        r"let o={}; o.\u0275prov=7; String(o.hasOwnProperty('ɵprov'))+o['ɵprov']",
    );
    assert_eq!(v.to_string(), "true7");
}

#[test]
fn an_escape_inside_a_name_joins_it() {
    let v = eval(r"var \u0061bc=5; let q={}; q.a\u0062c=3; String(abc)+q.abc");
    assert_eq!(v.to_string(), "53");
}

#[test]
fn a_spread_argument_reaches_a_constructor() {
    // Angular builds every service with `new Klass(...ju(deps))`. The spread
    // was read as one argument, so the constructor received nothing: the
    // renderer factory had no shared styles host and bootstrap threw
    // "undefined is not a function" at `addStyles`.
    let v = eval(
        "class A{constructor(a,b,c){this.n=[a,b,c].join(',')}}; let d=[1,2,3]; new A(...d).n",
    );
    assert_eq!(v.to_string(), "1,2,3");
}

#[test]
fn bitwise_operators_keep_their_precedence() {
    // `&` binds tighter than `^`, and `^` tighter than `|`; all three sit
    // below `+` and above equality. Angular's directive matcher runs
    // `r = 2 | 1 & r`: with one level for all three that is `(2 | 1) & r`, so
    // every attribute selector failed and `ngModel`/`formControl` never got a
    // value accessor.
    let v = eval("[2|1&4, 6&3|8, 1|2^3, 2**3**2, (5-1)&3].join(',')");
    assert_eq!(v.to_string(), "2,10,1,512,0");
}

#[test]
fn array_constructor_uses_its_arguments() {
    // `new Array(3)` makes three holes; any other argument list becomes the
    // elements. Angular builds each view with `new Array(host, true, false,
    // parent, ...)`, so returning an empty array here broke its rendering.
    assert_eq!(
        eval("[new Array(3).length, new Array(1, 2, 3).join(','), Array('a', 'b').length, new Array('5').length, new Array(0).length].join('|')").to_string(),
        "3|1,2,3|2|1|0"
    );
    assert_eq!(
        eval("var a = new Array(7); a.length + ':' + String(a[0] === undefined) + ':' + String(a[6] === undefined)").to_string(),
        "7:true:true"
    );
    assert_eq!(
        eval("var a = new Array('x', 'y'); a.length + ':' + a[0] + a[1]").to_string(),
        "2:xy"
    );
}

#[test]
fn loose_equality_does_not_convert_an_object_against_null() {
    // `null == object` is decided without ToPrimitive, so a self-referencing
    // array answers at once instead of recursing through `toString`.
    assert_eq!(
        eval("var a = []; a.push(a); String(null == a) + '|' + String(null != a) + '|' + String(a == null)").to_string(),
        "false|true|false"
    );
    assert_eq!(
        eval("var a = [1]; String(undefined == a) + '|' + String(a == undefined) + '|' + String(null == undefined)").to_string(),
        "false|false|true"
    );
    assert_eq!(
        eval("String(null == 0) + '|' + String(0 == null) + '|' + String(undefined == 0)").to_string(),
        "false|false|false"
    );
}

#[test]
fn function_prototype_call_apply_and_bind_are_values() {
    // Core-js builds its call helper as `Function.prototype.call.bind(...)`,
    // and Vue's bundle runs that at startup. The prototype object must answer
    // `call`, `apply` and `bind` as function values, where `this` is the
    // target, not only as members of one function value.
    assert_eq!(
        eval("function f(a, b) { return this.base + a + b; } var o = { base: 10 }; \
              typeof Function.prototype.call + '|' + \
              Function.prototype.call.call(f, o, 1, 2) + '|' + \
              Function.prototype.apply.call(f, o, [3, 4]) + '|' + \
              Function.prototype.call.bind(Function.prototype.call)(f, o, 5, 6)").to_string(),
        "function|13|17|21"
    );
    assert_eq!(
        eval("Function.prototype.bind.call(function (x) { return this.k + x; }, { k: 1 }, 2)()").to_number(),
        3.0
    );
}

#[test]
fn push_on_an_array_like_appends_at_its_length() {
    // `push` appends at index `length`; it must not walk the holes first.
    // Core-js probes `[].push.call({length: 4294967296}, 1)`, and a browser
    // answers at once instead of building four billion entries.
    assert_eq!(
        eval("var o = { length: 4294967296 }; String([].push.call(o, 1)) + '|' + String(o[4294967296]) + '|' + String(o.length)").to_string(),
        "4294967297|1|4294967297"
    );
    assert_eq!(
        eval("var a = { 0: 'x', length: 1 }; [].push.call(a, 'y'); a[0] + a[1] + a.length").to_string(),
        "xy2"
    );
    assert_eq!(
        eval("var h = { length: 2 }; [].push.call(h, 'z'); String(h[2]) + h.length").to_string(),
        "z3"
    );
}

#[test]
fn has_own_property_works_through_a_proxy_and_on_arrays() {
    // Vue reads its data through a reactive proxy and checks it with
    // `hasOwnProperty`. The proxy object stores no properties itself, so the
    // check must reach its target.
    assert_eq!(
        eval("var raw = { todos: [] }; var p = new Proxy(raw, { get: function (t, k) { return t[k]; } }); String(Object.prototype.hasOwnProperty.call(p, 'todos')) + '|' + String(p.hasOwnProperty('nope'))").to_string(),
        "true|false"
    );
    assert_eq!(
        eval("var a = [1, 2]; String(a.hasOwnProperty(0)) + '|' + String(a.hasOwnProperty(2)) + '|' + String(a.hasOwnProperty('length'))").to_string(),
        "true|false|true"
    );
}

#[test]
fn computed_chain_effect_replica() {
    // The shape Vue's reactivity uses: a ref, computed over computed, and a
    // render effect that subscribes to the outermost computed through a
    // scheduler.
    let src = r#"
        var active = null;
        function track(o) { if (active) { if (!o.dep) o.dep = new Set(); o.dep.add(active); } }
        function trigger(o) { if (!o.dep) return; var effects = [...o.dep];
            for (var i = 0; i < effects.length; i++) if (effects[i].computed) run(effects[i]);
            for (var j = 0; j < effects.length; j++) if (!effects[j].computed) run(effects[j]); }
        function run(e) { if (e.scheduler) e.scheduler(); else e.run(); }
        function Effect(fn, scheduler) { this.fn = fn; this.scheduler = scheduler; this.computed = false; }
        Effect.prototype.run = function () { var prev = active; active = this; try { return this.fn(); } finally { active = prev; } };
        function Computed(getter) { this._dirty = true; this.dep = undefined;
            this.effect = new Effect(getter, () => { if (!this._dirty) { this._dirty = true; trigger(this); } });
            this.effect.computed = this; }
        Object.defineProperty(Computed.prototype, "value", { get: function () {
            track(this); if (this._dirty) { this._dirty = false; this._value = this.effect.run(); } return this._value; } });
        function Ref(v) { this._v = v; }
        Object.defineProperty(Ref.prototype, "value", { get: function () { track(this); return this._v; },
            set: function (n) { this._v = n; trigger(this); } });
        var r = new Ref(0);
        var c1 = new Computed(() => r.value + 1);
        var c2 = new Computed(() => c1.value * 10);
        var seen = -1;
        var render = new Effect(() => { seen = c2.value; }, () => { render.run(); });
        render.run();
        var first = seen;
        r.value = 1;
        String(first) + '|' + String(c2.value) + '|' + String(seen);
    "#;
    assert_eq!(eval(src).to_string(), "10|20|20");
}

#[test]
fn spread_of_a_set_gives_its_elements() {
    assert_eq!(eval("[...new Set([1, 2, 3])].join(',')").to_string(), "1,2,3");
    assert_eq!(eval("var s = new Set(['a']); var a = [...s]; a.length + ':' + a[0] + ':' + (a[0] !== s)").to_string(), "1:a:true");
}

#[test]
fn array_includes_compares_objects_by_identity() {
    assert_eq!(
        eval("function f() {}; function g() {}; var a = [f]; String(a.includes(g)) + '|' + String(a.includes(f)) + '|' + String([1, 2, 3].includes(2, 2)) + '|' + String([1, 2, 3].includes(2))").to_string(),
        "false|true|false|true"
    );
}

#[test]
fn array_includes_uses_same_value_zero() {
    assert_eq!(
        eval("String([NaN].includes(NaN)) + '|' + String([1, 2, 3].includes(2, -3)) + '|' + String([1, 2, 3].includes(2, 3))").to_string(),
        "true|true|false"
    );
}




#[test]
fn array_push_through_reflect_apply_and_a_proxy() {
    // Vue's reactivity calls `Reflect.apply(Array.prototype.push, raw, args)`
    // on the raw array and reaches array methods through a Proxy.
    assert_eq!(
        eval(
            r#"
            var a = [1];
            Reflect.apply(Array.prototype.push, a, [2]);
            var p = new Proxy(a, {});
            p.push(3);
            Array.prototype.push.call(p, 4);
            String(a.length) + ',' + String(p.length) + ',' + a.join('/');
        "#
        )
        .to_string(),
        "4,4,1/2/3/4"
    );
}

#[test]
fn array_push_through_a_proxy_runs_the_set_trap() {
    // Vue's array instrumentation applies `push` to the reactive Proxy and
    // expects the `set` trap for the new index and `length`: that trap is what
    // queues the component update.
    assert_eq!(
        eval(
            r#"
            var raw = [1];
            var log = [];
            var p = new Proxy(raw, {
                set: function (t, k, v) { log.push(k); t[k] = v; return true; },
            });
            var len = p.push(2, 3);
            log.join(',') + '|' + String(len) + '|' + raw.join('/');
        "#
        )
        .to_string(),
        "1,2,length|3|1/2/3"
    );
}

#[test]
fn proxy_array_methods_delete_removed_indices_and_push_does_not_copy() {
    // `pop`, `shift` and `splice` remove indices from the target, and `push`
    // appends without reading the elements first. A copy made every push O(n),
    // and left the removed indices behind on a shorter array.
    let src = r#"
        var raw = [1, 2, 3];
        var log = [];
        var p = new Proxy(raw, {
            get: function (t, k) { log.push('get ' + String(k)); return t[k]; },
            set: function (t, k, v) { log.push('set ' + String(k)); t[k] = v; return true; },
            deleteProperty: function (t, k) { log.push('del ' + String(k)); delete t[k]; return true; },
        });
        log.length = 0;
        p.push(4);
        var pushLog = log.join(';');
        log.length = 0;
        var popped = p.pop();
        var popLog = log.join(';');
        var afterPop = raw.join('/') + ':' + ('3' in raw);
        log.length = 0;
        p.splice(0, 1);
        var spliceLog = log.join(';');
        [
            pushLog.indexOf('get 0') === -1,
            pushLog.indexOf('set length') !== -1,
            popped,
            popLog.indexOf('del 3') !== -1,
            afterPop,
            spliceLog.indexOf('del 2') !== -1,
            raw.join('/') + ':' + ('2' in raw),
        ].join('|');
    "#;
    assert_eq!(eval(src).to_string(), "true|true|4|true|1/2/3:false|true|2/3:false");
}



#[test]
fn try_and_finally_blocks_scope_their_own_declarations() {
    // A `try` (or `finally`) block is a block: a `let`/`const` in it shadows an
    // outer binding instead of overwriting it. Next's client does
    // `let t = a.err; try { let {component: t} = e; ... }`; the inner `t`
    // overwrote the outer one, so the route carried a component function as its
    // error and the page showed "A client-side exception has occurred".
    let src = r#"
        function shadowTry() { let v = 'fn'; try { let v = 'try'; } catch (e) {} return v; }
        function shadowFinally() { let v = 'fn'; try {} finally { let v = 'finally'; } return v; }
        function shadowConst() { const v = 'fn'; try { const v = 'try'; } catch (e) {} return v; }
        function closure() { try { let v = 'try'; return function () { return v; }; } catch (e) { return function () { return 'none'; }; } }
        [shadowTry(), shadowFinally(), shadowConst(), closure()()].join('|');
    "#;
    assert_eq!(eval(src).to_string(), "fn|fn|fn|try");
}

#[test]
fn symbol_statics_are_own_properties_a_wrapper_can_copy() {
    // core-js's `Symbol.prototype.description` module builds a wrapper around
    // `Symbol` and copies the constructor's own properties onto it. A virtual
    // `for`/`keyFor`/well-known symbol would not be copied, so `Symbol.for`
    // vanished and every React bundle threw at `Symbol.for("react.element")`.
    let src = r#"
        var names = Object.getOwnPropertyNames(Symbol);
        var Wrapper = function Symbol() {};
        names.forEach(function (k) {
            Object.defineProperty(Wrapper, k, Object.getOwnPropertyDescriptor(Symbol, k));
        });
        [
            names.indexOf('for') !== -1,
            names.indexOf('iterator') !== -1,
            typeof Object.getOwnPropertyDescriptor(Symbol, 'for').value,
            typeof Wrapper.for,
            Wrapper.for('k') === Symbol.for('k'),
            Wrapper.keyFor(Symbol.for('k')),
            Wrapper.iterator === Symbol.iterator,
        ].join('|');
    "#;
    assert_eq!(
        eval(src).to_string(),
        "true|true|function|function|true|k|true"
    );
}

#[test]
fn promise_prototype_constructor_and_instanceof() {
    let src = r#"
        [
            String(Promise.prototype.constructor === Promise),
            String(Promise.resolve([]) instanceof Promise),
            Object.prototype.toString.call(Promise.resolve()),
            typeof Promise.resolve([]).then,
        ].join('|');
    "#;
    assert_eq!(eval(src).to_string(), "true|true|[object Promise]|function");
}

#[test]
fn strings_and_arrays_expose_the_iterator_protocol() {
    // core-js walks a string with `obj[Symbol.iterator]` (its own `Array.from`),
    // so the protocol must answer for a primitive string, an array and a wrapper.
    let src = r#"
        var it = "ab"[Symbol.iterator]();
        var first = it.next();
        var arr = [1, 2][Symbol.iterator]();
        [
            first.value, first.done, arr.next().value,
            Array.from("abc").join("-"),
            Array.from("abc").length,
        ].join("|");
    "#;
    assert_eq!(eval(src).to_string(), "a|false|1|a-b-c|3");
}

#[test]
fn object_wraps_a_string_with_length_and_characters() {
    let src = r#"
        var w = Object("abc");
        [typeof w, w.length, w[1], w.valueOf(), [...w].join("-"), Array.from(w).join("-")].join("|");
    "#;
    assert_eq!(eval(src).to_string(), "object|3|b|abc|a-b-c|a-b-c");
}


#[test]
fn sets_and_maps_iterate_through_the_protocol() {
    let src = r#"
        var s = new Set([1, 2]);
        var it = s.values();
        var m = new Map([["a", 1]]);
        [
            it.next().value, typeof s.keys, Array.from(s).join("-"), [...s].join("-"),
            s.entries().next().value.join(":"),
            Array.from(m).length, [...m][0][0],
        ].join("|");
    "#;
    // `keys` is the iterator method, not an array.
    assert_eq!(
        eval(src).to_string(),
        "1|function|1-2|1-2|1:1|1|a"
    );
}
