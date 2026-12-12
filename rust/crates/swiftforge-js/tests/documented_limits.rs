//! The `docs/standards/js/` limit rows: each documented limit must still match
//! what the engine does.

mod support;

use support::{eval, eval_with_modules};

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
    // delegated generator is yielded as an object, and `yield` is not an
    // assignment or update target (`yield 1 = 2` and `yield++` both fail).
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
        "SyntaxError"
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

#[test]
fn documented_boxed_primitive_limits_match_the_engine() {
    assert_eq!(eval("JSON.stringify(new Number(2))").to_string(), "{}");
    assert_eq!(eval("JSON.stringify(new String('x'))").to_string(), "{}");
    assert_eq!(eval("typeof new String('ab').length").to_string(), "undefined");
    assert_eq!(eval("typeof new Number(1.5).toFixed").to_string(), "undefined");

}
