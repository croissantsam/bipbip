//! Core language: expressions, statements, scoping, destructuring and the
//! syntax the engine must accept.

mod support;

use support::{eval, eval_logs, eval_num, eval_str};

#[test]
fn global_this_names_the_global_object() {
    assert_eq!(eval_str("typeof globalThis"), "object");
    assert_eq!(eval_str("globalThis.globalThis === globalThis"), "true");
    assert_eq!(eval_str("globalThis.Object === Object"), "true");
    assert_eq!(eval_str("globalThis.Math === Math"), "true");
    // A write on it is a global binding, and a global `var` is readable on it.
    assert_eq!(eval_str("globalThis.__x = 7; __x"), "7");
    assert_eq!(eval_str("var __y = 3; globalThis.__y"), "3");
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
fn switch_takes_the_matching_case() {
    assert_eq!(eval_num("let x = 0; switch (2) { case 1: x = 1; break; case 2: x = 2; break; default: x = 3; } x"), 2.0);
    assert_eq!(eval_num("let x = 0; switch (9) { case 1: x = 1; break; default: x = 3; } x"), 3.0);
    // No `break` means fallthrough, as in JS.
    assert_eq!(eval_num("let x = 0; switch (1) { case 1: x = 1; case 2: x = x + 10; } x"), 11.0);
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
    assert_eq!(eval_logs("console.log('hello', 42);"), "hello 42");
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
fn member_access_on_a_nullish_base_is_lenient() {
    // Deliberate deviation from JS, which throws a TypeError: a member access
    // on `null`/`undefined` yields `undefined`.
    assert_eq!(eval("let a = null; a.b").to_string(), "undefined");
    assert_eq!(eval("let a = undefined; a.b").to_string(), "undefined");
    assert_eq!(eval("let a = null; a.b.c").to_string(), "undefined");
    assert_eq!(eval("let a = null; a[0]").to_string(), "undefined");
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
