//! Built-in objects: arrays, Map/Set/WeakMap, JSON, Date, Intl, typed arrays,
//! promises, iteration and `eval`/`import`.

mod support;

use support::{eval, eval_num, eval_with_modules};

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
fn request_idle_callback_runs_immediately() {
    // A stub: no idle scheduling, the callback runs synchronously with no
    // `IdleDeadline` argument.
    assert_eq!(eval_num("let n = 0; requestIdleCallback(function () { n = n + 1; }); n"), 1.0);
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
