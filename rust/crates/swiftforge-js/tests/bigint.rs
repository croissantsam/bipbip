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
