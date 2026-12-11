//! Classes and error objects: `extends`/`super`, private fields, static blocks
//! and the error class chain.

mod support;

use support::eval;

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
