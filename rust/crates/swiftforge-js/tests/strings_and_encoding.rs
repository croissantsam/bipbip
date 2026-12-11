//! String methods, UTF-16 indexing and the base64/URI codecs.

mod support;

use support::{eval, eval_num};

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
fn string_methods_and_from_char_code() {
    assert_eq!(eval("'abc'.startsWith('ab')").to_string(), "true");
    assert_eq!(eval("'abc'.startsWith('bc')").to_string(), "false");
    assert_eq!(eval("'  a  '.trimEnd()").to_string(), "  a");
    assert_eq!(eval("'abcdef'.substr(1, 3)").to_string(), "bcd");
    assert_eq!(eval("String.fromCharCode(65, 66)").to_string(), "AB");
}

#[test]
fn text_decoder_decodes_utf8_bytes() {
    assert_eq!(eval("new TextDecoder().decode(new Uint8Array([104, 105]))").to_string(), "hi");
    // A multi-byte character survives an encoder/decoder round trip.
    assert_eq!(eval("let b = new TextEncoder().encode('é'); new TextDecoder().decode(b)").to_string(), "é");
    assert_eq!(eval("new TextDecoder().decode(new Uint8Array([]))").to_string(), "");
}
