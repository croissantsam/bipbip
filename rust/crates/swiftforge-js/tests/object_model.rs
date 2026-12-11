//! Object semantics: property definition, descriptors, prototypes, conversion
//! hooks, wrapper objects and evaluation caches.

mod support;

use support::{eval, eval_num};

#[test]
fn computed_object_keys() {
    assert_eq!(eval_num("let k = 'a'; let o = {[k]: 1}; o.a"), 1.0);
    // The key expression is evaluated, not taken literally.
    assert_eq!(eval_num("({[1 + 1]: 5})[2]"), 5.0);
    // A computed key mixes with plain ones.
    assert_eq!(eval_num("let k = 'x'; ({[k]: 1, y: 2}).y"), 2.0);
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
fn instanceof_walks_the_prototype_chain() {
    assert_eq!(eval("function A() {}; let a = new A(); a instanceof A").to_string(), "true");
    assert_eq!(eval("function A() {}; let a = new A(); a instanceof function () {}").to_string(), "false");
    assert_eq!(eval("function A() {}; let b = {}; b instanceof A").to_string(), "false");
    // A primitive is never an instance.
    assert_eq!(eval("function A() {}; 1 instanceof A").to_string(), "false");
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
fn object_wraps_a_string_with_length_and_characters() {
    let src = r#"
        var w = Object("abc");
        [typeof w, w.length, w[1], w.valueOf(), [...w].join("-"), Array.from(w).join("-")].join("|");
    "#;
    assert_eq!(eval(src).to_string(), "object|3|b|abc|a-b-c|a-b-c");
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
