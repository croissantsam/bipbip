//! Proxy traps and the Reflect API, including array methods routed through a
//! proxy.

mod support;

use support::eval;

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
