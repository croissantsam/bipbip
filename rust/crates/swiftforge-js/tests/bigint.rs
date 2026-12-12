//! `BigInt`: the literal, the operators, the conversion and its methods.
//!
//! Each test is a sentence about one rule a page reads: precision, the
//! `TypeError` a mix raises, the `RangeError` a zero divisor raises, and the
//! truth of `1n == 1` that a feature check depends on.

mod support;

use support::{eval, eval_result, eval_str};

#[test]
fn a_bigint_literal_keeps_every_digit() {
    // 2^53 + 1 is the first integer a double cannot hold; a BigInt holds it.
    assert_eq!(
        eval_str("123456789012345678901234567890n + 1n"),
        "123456789012345678901234567891"
    );
    assert_eq!(eval_str("9007199254740993n - 0n"), "9007199254740993");
    assert_eq!(eval_str("(2n ** 53n + 1n) % 10n"), "3");
}

#[test]
fn numeric_separators_are_allowed_in_a_bigint_literal() {
    // `_` is a group separator, not a digit: the value keeps every digit and
    // the separator never reaches it.
    assert_eq!(eval_str("1_000n"), "1000");
    assert_eq!(eval_str("0x1_Fn"), "31");
    assert_eq!(eval_str("0b1010_1010n"), "170");
    assert_eq!(eval_str("0o1_7n"), "15");
    assert_eq!(eval_str("1_000 + 1"), "1001");
    assert_eq!(eval_str("1_000.5"), "1000.5");
    // A separator sits between two digits, nowhere else.
    for src in ["1_n", "1__0n", "0x_1n", "1_.0", "1._0", "1_e2", "1e_2"] {
        assert!(eval_result(src).is_err(), "{src} must not parse");
    }
}

#[test]
fn a_radix_prefix_is_read_in_its_own_radix() {
    assert_eq!(eval_str("0x1fn"), "31");
    assert_eq!(eval_str("0b101n"), "5");
    assert_eq!(eval_str("0o17n"), "15");
    assert_eq!(eval_str("0xFFn.toString(16)"), "ff");
}

#[test]
fn typeof_a_bigint_is_bigint() {
    assert_eq!(eval_str("typeof 1n"), "bigint");
    assert_eq!(eval_str("typeof 1n === 'bigint'"), "true");
    assert_eq!(eval_str("Object.prototype.toString.call(1n)"), "[object BigInt]");
    // The suffix is not part of the value, and a fraction is not a literal.
    assert!(eval_result("1.5n").is_err());
    assert!(eval_result("1e3n").is_err());
}

#[test]
fn arithmetic_between_a_bigint_and_a_number_throws() {
    for src in ["1n + 1", "1 * 2n", "3n - 1.5", "1n / 2", "2n ** 2"] {
        let err = eval_result(src).expect_err(src);
        assert!(err.contains("TypeError"), "{src}: {err}");
    }
    // The unary plus has no BigInt meaning either.
    let err = eval_result("+1n").expect_err("+1n");
    assert!(err.contains("TypeError"), "{err}");
}

#[test]
fn division_truncates_and_a_zero_divisor_throws() {
    assert_eq!(eval_str("-7n / 2n"), "-3");
    assert_eq!(eval_str("7n % -2n"), "1");
    assert_eq!(eval_str("-7n % 2n"), "-1");
    for src in ["1n / 0n", "1n % 0n"] {
        let err = eval_result(src).expect_err(src);
        assert!(err.contains("RangeError"), "{src}: {err}");
    }
}

#[test]
fn a_bitwise_operation_reads_a_negative_value_as_twos_complement() {
    assert_eq!(eval_str("-1n & 5n"), "5");
    assert_eq!(eval_str("-5n | 3n"), "-5");
    assert_eq!(eval_str("-5n ^ 3n"), "-8");
    assert_eq!(eval_str("~5n"), "-6");
    assert_eq!(eval_str("-7n >> 1n"), "-4");
    assert_eq!(eval_str("1n << 100n"), "1267650600228229401496703205376");
    // A BigInt has no unsigned shift.
    let err = eval_result("1n >>> 1n").expect_err("1n >>> 1n");
    assert!(err.contains("TypeError"), "{err}");
}

#[test]
fn the_exponentiation_operator_multiplies_the_base_by_itself() {
    assert_eq!(eval_str("2n ** 64n"), "18446744073709551616");
    assert_eq!(eval_str("2n ** 0n"), "1");
    let err = eval_result("2n ** -1n").expect_err("2n ** -1n");
    assert!(err.contains("RangeError"), "{err}");
}

#[test]
fn to_string_answers_the_digits_in_the_radix_it_was_given() {
    assert_eq!(eval_str("255n.toString()"), "255");
    assert_eq!(eval_str("255n.toString(16)"), "ff");
    assert_eq!(eval_str("255n.toString(2)"), "11111111");
    assert_eq!(eval_str("(-255n).toString(36)"), "-73");
    assert!(eval_result("255n.toString(1)").is_err());
}

#[test]
fn the_bigint_function_converts_its_argument() {
    assert_eq!(eval_str("BigInt('9007199254740993')"), "9007199254740993");
    assert_eq!(eval_str("BigInt('0x1f')"), "31");
    assert_eq!(eval_str("BigInt(true) + BigInt('')"), "1");
    assert_eq!(eval_str("BigInt(42)"), "42");
    assert!(eval_result("BigInt(1.5)").is_err());
    assert!(eval_result("BigInt(undefined)").is_err());
    assert!(eval_result("BigInt('12x')").is_err());
}

#[test]
fn as_int_n_and_as_uint_n_wrap_the_value_into_their_width() {
    assert_eq!(eval_str("BigInt.asUintN(8, -1n)"), "255");
    assert_eq!(eval_str("BigInt.asIntN(8, 255n)"), "-1");
    assert_eq!(eval_str("BigInt.asUintN(64, 2n ** 63n)"), "9223372036854775808");
    assert_eq!(eval_str("BigInt.asIntN(0, 5n)"), "0");
}

#[test]
fn new_is_refused_and_a_plain_call_still_converts() {
    // `BigInt` has no `[[Construct]]`, so `new BigInt(1)` throws even though
    // the same arguments work as a call.
    let err = eval_result("new BigInt(1)").expect_err("new BigInt(1)");
    assert!(err.contains("TypeError"), "{err}");
    assert_eq!(eval_str("BigInt(7)"), "7");
    assert_eq!(eval_str("BigInt.call({}, 7)"), "7");
}

#[test]
fn object_boxes_a_bigint() {
    assert_eq!(eval_str("typeof Object(1n)"), "object");
    assert_eq!(eval_str("Object.prototype.toString.call(Object(1n))"), "[object BigInt]");
    assert_eq!(eval_str("Object(1n).valueOf() === 1n"), "true");
    assert_eq!(eval_str("Object(255n).toString(16)"), "ff");
    // The box answers the primitive to an operator, as `new Number(2)` does.
    assert_eq!(eval_str("Object(2n) - 1n"), "1");
    assert_eq!(eval_str("2n + Object(3n)"), "5");
}

#[test]
fn a_bigint_has_a_prototype_object() {
    // The boxed value is an instance of the constructor and inherits from the
    // object the constructor names, the way `new Number(2)` does.
    assert_eq!(
        eval_str("Object.getPrototypeOf(Object(1n)) === BigInt.prototype"),
        "true"
    );
    assert_eq!(eval_str("Object(1n) instanceof BigInt"), "true");
    assert_eq!(eval_str("BigInt.prototype.constructor === BigInt"), "true");
    // A primitive is not an instance, and it reads the same methods.
    assert_eq!(eval_str("1n instanceof BigInt"), "false");
    assert_eq!(eval_str("BigInt.prototype.toString.call(1n)"), "1");
    assert_eq!(
        eval_str("BigInt.prototype.valueOf.call(Object(7n)) === 7n"),
        "true"
    );
    assert_eq!(eval_str("Object(255n).toString(16)"), "ff");
    // There is one implementation, on the prototype: the primitive has no copy
    // of its own, so deleting the prototype method takes it away from both.
    assert_eq!(eval_str("(1n).toString === BigInt.prototype.toString"), "true");
    assert_eq!(
        eval_str(
            "(function(){ delete BigInt.prototype.toString; return typeof (1n).toString; })()"
        ),
        "undefined"
    );
    // A method added to the prototype is readable from the primitive.
    assert_eq!(
        eval_str("BigInt.prototype.double = function(){ return this * 2n; }; (21n).double()"),
        "42"
    );
}

#[test]
fn a_bigint_typed_array_holds_a_whole_64_bit_integer() {
    assert_eq!(eval_str("new BigInt64Array(2).length"), "2");
    assert_eq!(eval_str("new BigInt64Array(2).byteLength"), "16");
    assert_eq!(eval_str("BigInt64Array.BYTES_PER_ELEMENT"), "8");
    assert_eq!(eval_str("typeof new BigInt64Array(1)[0]"), "bigint");
    assert_eq!(eval_str("let a = new BigInt64Array([1n, 2n]); a[0] + a[1]"), "3");
    // The unsigned class keeps the top bit that the signed one reads as sign.
    assert_eq!(
        eval_str("new BigUint64Array([2n ** 64n - 1n])[0]"),
        "18446744073709551615"
    );
    assert_eq!(
        eval_str("new BigInt64Array([2n ** 63n])[0]"),
        "-9223372036854775808"
    );
    assert_eq!(
        eval_str("Object.prototype.toString.call(new BigInt64Array(0))"),
        "[object BigInt64Array]"
    );
}

#[test]
fn a_bigint_typed_array_store_wraps_and_refuses_a_number() {
    assert_eq!(
        eval_str("let a = new BigInt64Array(1); a[0] = 2n ** 64n; a[0]"),
        "0"
    );
    assert_eq!(
        eval_str("let b = new BigUint64Array(1); b[0] = -1n; b[0]"),
        "18446744073709551615"
    );
    // `ToBigInt` refuses a number, and the constructor applies it per element.
    for src in [
        "let a = new BigInt64Array(1); a[0] = 1; a[0]",
        "let a = new BigInt64Array(1); a[0] = '1'; a[0]",
        "new BigInt64Array([1])",
    ] {
        let err = eval_result(src).expect_err(src);
        assert!(err.contains("TypeError"), "{src}: {err}");
    }
}

#[test]
fn a_data_view_reads_and_writes_a_bigint() {
    let src = "let d = new DataView(new ArrayBuffer(8)); d.setBigInt64(0, -1n); d.getBigUint64(0)";
    assert_eq!(eval_str(src), "18446744073709551615");
    let src = "let d = new DataView(new ArrayBuffer(8)); d.setBigUint64(0, 2n ** 63n); d.getBigInt64(0)";
    assert_eq!(eval_str(src), "-9223372036854775808");
    let err = eval_result("let d = new DataView(new ArrayBuffer(8)); d.setBigInt64(0, 1)")
        .expect_err("a number into setBigInt64");
    assert!(err.contains("TypeError"), "{err}");
}

#[test]
fn a_comparison_mixes_a_bigint_with_a_number_and_a_string() {
    assert_eq!(eval_str("1n == 1"), "true");
    assert_eq!(eval_str("1n === 1"), "false");
    assert_eq!(eval_str("1n === 1n"), "true");
    assert_eq!(eval_str("10n == 10"), "true");
    assert_eq!(eval_str("1n < 2"), "true");
    assert_eq!(eval_str("2n > 1.5"), "true");
    assert_eq!(eval_str("2n <= 2"), "true");
    assert_eq!(eval_str("1n == '1'"), "true");
    assert_eq!(eval_str("0n < 1e-9"), "true");
    assert_eq!(eval_str("({a: 1n}).a + 1n"), "2");
}

#[test]
fn printing_a_bigint_answers_its_decimal_digits() {
    assert_eq!(eval_str("String(0n)"), "0");
    assert_eq!(eval_str("'' + 5n"), "5");
    assert_eq!(eval_str("1n + 'x'"), "1x");
    assert_eq!(eval_str("`${2n ** 100n}`"), "1267650600228229401496703205376");
    assert_eq!(eval_str("Number(1n)"), "1");
    assert_eq!(eval_str("Boolean(0n)"), "false");
    assert_eq!(eval_str("[1n, 2n].join('-')"), "1-2");
}

#[test]
fn json_refuses_a_bigint() {
    let err = eval_result("JSON.stringify({a: 1n})").expect_err("stringify");
    assert!(err.contains("TypeError"), "{err}");
    // The same call without a BigInt still writes the object.
    assert_eq!(eval_str("JSON.stringify({a: 1})"), r#"{"a":1}"#);
}

#[test]
fn a_bigint_inside_a_function_body_still_computes() {
    // The bytecode tier refuses a program it cannot carry, and the walker runs
    // it: the answer must be the same either way.
    let src = "function sum(n){ let s = 0n; for (let i = 0n; i < n; i += 1n) { s += i * 2n; } return s; } sum(5n).toString()";
    assert_eq!(eval_str(src), "20");
    assert_eq!(eval(src).to_string(), "20");
}
