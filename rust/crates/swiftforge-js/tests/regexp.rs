//! RegExp semantics: flags, `lastIndex`, `exec`/`test`/`matchAll`, `replace`
//! expansion and the named-group callback order.

mod support;

use support::{eval, eval_num};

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
