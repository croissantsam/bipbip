//! Early errors the parser must raise before the program runs. Each test
//! names the rule it pins, in the order test262 checks them.

use swiftforge_js_syntax::{parse, parse_module};

#[track_caller]
fn rejects(src: &str) {
    match parse(src) {
        Ok(_) => panic!("{src} must not parse"),
        Err(e) => assert!(
            e.to_string().contains("SyntaxError"),
            "{src}: expected a SyntaxError, got {e}"
        ),
    }
}

#[track_caller]
fn accepts(src: &str) {
    if let Err(e) = parse(src) {
        panic!("{src} must parse: {e}");
    }
}

// --- Assignment targets -------------------------------------------------

#[test]
fn a_call_is_not_an_assignment_target() {
    rejects("f() = 1;");
    rejects("new C() = 1;");
    accepts("f().x = 1;");
}

#[test]
fn a_literal_is_not_an_assignment_target() {
    rejects("1 = 2;");
    rejects("'s' = 1;");
    rejects("true = 1;");
    rejects("null = 1;");
}

#[test]
fn this_is_not_an_assignment_target() {
    rejects("this = 1;");
    accepts("this.x = 1;");
}

#[test]
fn an_optional_chain_is_not_an_assignment_target() {
    rejects("a?.b = 1;");
    rejects("a?.b.c = 1;");
    rejects("a?.b++ ;");
    accepts("a.b = 1;");
}

#[test]
fn an_array_pattern_element_must_be_a_target() {
    rejects("[a + b] = [1];");
    accepts("[a, b.c] = [1, 2];");
    accepts("[a, ...rest] = [1, 2];");
}

#[test]
fn an_object_pattern_value_must_be_a_target() {
    rejects("({ a: 1 } = {});");
    accepts("({ a: b.c } = {});");
    accepts("({ a = 1 } = {});");
}

#[test]
fn a_rest_element_must_be_last_in_a_pattern() {
    rejects("[...a, b] = [];");
    rejects("({ ...a, b } = {});");
    accepts("[...a] = [];");
    accepts("({ ...a } = {});");
}

#[test]
fn an_update_needs_an_assignment_target() {
    rejects("++1;");
    rejects("(a + b)++;");
    rejects("a?.b++;");
    accepts("++a;");
    accepts("a.b--;");
}

#[test]
fn a_compound_assignment_needs_a_simple_target() {
    rejects("[a] += 1;");
    rejects("({ a } /= 2);");
    accepts("a += 1;");
}

#[test]
fn a_parenthesized_name_is_still_a_target() {
    accepts("(a) = 1;");
    rejects("(a, b) = 1;");
}

// --- Class elements -----------------------------------------------------

#[test]
fn a_class_cannot_declare_two_constructors() {
    rejects("class C { constructor() {} constructor() {} }");
    accepts("class C { constructor() {} static constructor() {} }");
}

#[test]
fn a_constructor_cannot_be_async_or_a_generator() {
    rejects("class C { async constructor() {} }");
    rejects("class C { *constructor() {} }");
    rejects("class C { async *constructor() {} }");
}

#[test]
fn a_constructor_cannot_be_a_getter_or_setter() {
    rejects("class C { get constructor() {} }");
    rejects("class C { set constructor(v) {} }");
}

#[test]
fn a_class_field_cannot_be_named_constructor() {
    rejects("class C { constructor = 1 }");
    rejects("class C { static constructor = 1 }");
}

#[test]
fn a_static_member_cannot_be_named_prototype() {
    rejects("class C { static prototype() {} }");
    rejects("class C { static prototype = 1 }");
    rejects("class C { static get prototype() {} }");
    accepts("class C { prototype() {} }");
}

#[test]
fn a_private_name_cannot_be_constructor() {
    rejects("class C { #constructor() {} }");
    rejects("class C { #constructor; }");
}

#[test]
fn a_duplicate_private_name_is_an_early_error() {
    rejects("class C { #x; #x; }");
    rejects("class C { #m() {} #m() {} }");
    rejects("class C { get #x() {} get #x() {} }");
}

#[test]
fn a_private_getter_and_setter_pair_is_allowed() {
    accepts("class C { get #x() { return 1 } set #x(v) {} }");
    rejects("class C { get #x() {} set #x(v) {} #x; }");
}

// --- Parameters ---------------------------------------------------------

#[test]
fn duplicate_parameters_are_allowed_in_a_sloppy_function() {
    accepts("function f(a, a) {}");
    accepts("(function (a, a) {});");
    accepts("function f(a, a,) {}");
}

#[test]
fn duplicate_parameters_in_a_strict_function_are_an_early_error() {
    rejects("function f(a, a) { 'use strict'; }");
    rejects("'use strict'; function f(a, a) {}");
    rejects("(function (a, a) { 'use strict'; });");
    assert!(parse_module("function f(a, a) {}").is_err());
}

#[test]
fn duplicate_parameters_in_a_non_simple_list_are_an_early_error() {
    rejects("function f(a, a = 1) {}");
    rejects("function f({ a }, { a }) {}");
    rejects("function f(a, ...a) {}");
}

#[test]
fn duplicate_parameters_in_a_method_or_an_arrow_are_an_early_error() {
    rejects("({ m(a, a) {} });");
    rejects("((a, a) => 1);");
    rejects("((a, a) => {});");
    rejects("class C { m(a, a) {} }");
    accepts("function f(a, a) {}");
}

#[test]
fn a_rest_parameter_must_be_the_last_parameter() {
    rejects("function f(...a, b) {}");
    rejects("function f(...a,) {}");
    rejects("((...a, b) => 1);");
    rejects("class C { m(...a, b) {} }");
    accepts("function f(a, ...b) {}");
    accepts("function f(...a) {}");
    accepts("function f(a, b,) {}");
}

#[test]
fn a_rest_parameter_cannot_have_an_initializer() {
    rejects("function f(...a = 1) {}");
    rejects("((...a = 1) => 1);");
}

#[test]
fn use_strict_with_a_non_simple_parameter_list_is_an_early_error() {
    rejects("function f(a = 1) { 'use strict'; }");
    rejects("function f(...rest) { 'use strict'; }");
    rejects("function f({ a }) { 'use strict'; }");
    accepts("function f(a = 1) {}");
}

#[test]
fn eval_and_arguments_are_not_parameter_names_in_strict_code() {
    rejects("function f(eval) { 'use strict'; }");
    rejects("function f(arguments) { 'use strict'; }");
    rejects("((eval) => { 'use strict'; });");
    assert!(parse_module("function f(arguments) {}").is_err());
    accepts("function f(eval) {}");
    accepts("function f(arguments) {}");
}

// --- Strict directives --------------------------------------------------

#[test]
fn a_use_strict_directive_makes_the_rest_of_the_code_strict() {
    rejects("'use strict'; with (x) {};");
    rejects("'use strict'; delete x;");
    accepts("with (x) {};");
    accepts("delete x;");
}

#[test]
fn with_is_not_allowed_in_strict_code() {
    rejects("function f() { 'use strict'; with (x) {} }");
    rejects("(() => { 'use strict'; with (x) {} });");
    assert!(parse_module("with (x) {}").is_err());
    accepts("function f() { with (x) {} }");
}

#[test]
fn delete_of_a_name_is_not_allowed_in_strict_code() {
    rejects("function f() { 'use strict'; delete x; }");
    rejects("'use strict'; delete (x);");
    accepts("function f() { 'use strict'; delete x.y; }");
    accepts("function f() { delete x; }");
}

#[test]
fn legacy_octal_literals_are_not_allowed_in_strict_code() {
    rejects("'use strict'; 010;");
    rejects("function f() { 'use strict'; 0777; }");
    rejects("class C { x = 010; }");
    accepts("010;");
    accepts("'use strict'; 0o10;");
}

#[test]
fn legacy_octal_escapes_are_not_allowed_in_strict_code() {
    rejects("'use strict'; '\\1';");
    rejects("function f() { 'use strict'; '\\8'; }");
    accepts("'\\1';");
    accepts("'use strict'; '\\0';");
}

#[test]
fn an_escaped_use_strict_string_is_not_a_directive() {
    accepts("function f(a, a) { 'use\\x20strict'; }");
    accepts("function f() { 'use\\x20strict'; with (x) {} }");
}

#[test]
fn eval_and_arguments_are_not_assignable_in_strict_code() {
    rejects("function f() { 'use strict'; eval = 1; }");
    rejects("'use strict'; arguments++;");
    rejects("'use strict'; [eval] = [1];");
    accepts("eval = 1;");
    accepts("function f() { arguments = 1; }");
}

#[test]
fn a_class_body_is_strict_code() {
    rejects("class C { m() { with (x) {} } }");
    rejects("class C { x = 010; }");
    rejects("class C { m() { delete x; } }");
    accepts("function f() { with (x) {} }");
}

#[test]
fn eval_and_arguments_are_not_binding_names_in_strict_code() {
    rejects("'use strict'; var eval;");
    rejects("'use strict'; let arguments;");
    rejects("'use strict'; function eval() {}");
    rejects("'use strict'; (function arguments() {});");
    rejects("function f() { 'use strict'; try {} catch (eval) {} }");
    rejects("'use strict'; class eval {}");
    accepts("var eval;");
    accepts("function f(arguments) {}");
    accepts("try {} catch (eval) {}");
}

// --- RegExp literals ----------------------------------------------------

#[test]
fn a_regexp_literal_rejects_an_unknown_or_duplicate_flag() {
    rejects("var r = /a/x;");
    rejects("var r = /a/gg;");
    rejects("var r = /a/uv;");
    accepts("var r = /a/gi;");
    accepts("var r = /a/dy;");
}

#[test]
fn a_regexp_literal_rejects_an_unbalanced_group_or_class() {
    rejects("var r = /(/;");
    rejects("var r = /a)/;");
    rejects("var r = /[a/;");
    accepts("var r = /(a)(b)/;");
    accepts("var r = /[a]/;");
    accepts("var r = /\\]/;");
    accepts("var r = /a\\)b/;");
}

#[test]
fn a_regexp_quantifier_needs_something_to_repeat() {
    rejects("var r = /+/;");
    rejects("var r = /a|+/;");
    rejects("var r = /(*)/;");
    accepts("var r = /a*/;");
    accepts("var r = /(a)?/;");
}

#[test]
fn a_unicode_quantifier_range_must_be_ordered() {
    rejects("var r = /a{2,1}/u;");
    rejects("var r = /a{2,1}/v;");
    accepts("var r = /a{2,1}/;");
    accepts("var r = /a{1,2}/u;");
}

#[test]
fn a_regexp_group_name_must_be_an_identifier() {
    rejects("var r = /(?<1a>x)/;");
    rejects("var r = /(?<a b>x)/;");
    accepts("var r = /(?<name>x)/;");
    accepts("var r = /(?<=a)b/;");
}

#[test]
fn a_duplicate_regexp_group_name_is_an_early_error() {
    rejects("var r = /(?<a>x)(?<a>y)/;");
    accepts("var r = /(?<a>x)(?<b>y)/;");
    // One name per alternative is the duplicate-named-groups proposal.
    accepts("var r = /(?<a>x)|(?<a>y)/;");
}

// --- Contextual keywords: await, yield, super ---------------------------

#[test]
fn await_is_a_keyword_in_async_code() {
    accepts("async function f() { await x; }");
    rejects("async function f(await) {}");
    rejects("async function f() { var await; }");
    rejects("(async (await) => 1);");
    rejects("async function f() { let await; }");
}

#[test]
fn await_is_a_keyword_in_module_code() {
    accepts("await 1;");
    assert!(parse_module("var await;").is_err());
    assert!(parse_module("function f(await) {}").is_err());
    // Reserving `await` survives a nested function, as Node does.
    assert!(parse_module("function f() { var await; }").is_err());
    rejects("async function f() { function g(await) {} }");
}

#[test]
fn await_is_a_plain_name_outside_async_code() {
    accepts("var await = 1;");
    accepts("function f(await) {}");
    accepts("await + 1;");
}

#[test]
fn yield_is_a_keyword_in_a_generator() {
    accepts("function* g() { yield 1; }");
    accepts("function* g() { yield; }");
    rejects("function* g(yield) {}");
    rejects("function* g() { var yield; }");
    // A nested plain function keeps `yield` usable: the keyword stops at the
    // generator's own boundary.
    accepts("function* g() { function h() { var yield = 1; } }");
    // A function expression's own name is its own binding.
    accepts("function* g() { (function yield() {}); }");
    // A template hole keeps the generator's context.
    accepts("function* g() { return `${yield 1}`; }");
}

#[test]
fn yield_is_a_reserved_word_in_strict_code() {
    rejects("'use strict'; var yield;");
    rejects("function f(yield) { 'use strict'; }");
    accepts("var yield = 1;");
    accepts("function f(yield) {}");
}

#[test]
fn super_is_only_allowed_inside_a_method() {
    accepts("({ m() { return super.x; } });");
    // An arrow inherits the `super` of the method that contains it.
    accepts("class B extends A { m() { return (() => super.m()); } }");
    accepts("class B extends A { constructor() { (() => super()); } }");
    accepts("class C { m() { return super.x; } }");
    accepts("class C extends B { constructor() { super(1); } }");
    rejects("super.x;");
    rejects("function f() { super.x; }");
    rejects("class C { m() { function f() { super.x; } } }");
}

#[test]
fn super_must_be_a_call_or_a_member_access() {
    accepts("({ m() { super[0]; } });");
    rejects("({ m() { super; } });");
    rejects("({ m() { super + 1; } });");
    rejects("({ m() { super = 1; } });");
    rejects("({ m() { new super(); } });");
}

#[test]
fn super_call_is_only_allowed_in_a_derived_constructor() {
    accepts("class C extends B { constructor() { super(1); } }");
    rejects("class C { constructor() { super(); } }");
    rejects("class C extends B { m() { super(); } }");
}

#[test]
fn await_is_not_allowed_in_a_static_block_or_a_field() {
    rejects("class C { static { await; } }");
    rejects("class C { static { var await; } }");
    rejects("class C { x = await; }");
    // A reference is an error at any depth, an arrow parameter default too.
    rejects("class C { static { ((x = await) => 0); } }");
    accepts("class C { static { let x = 1; } }");
    // The restriction stops at the next function or arrow body.
    accepts("class C { static { (() => { function await() {} }); } }");
}

#[test]
fn await_cannot_follow_new() {
    assert!(parse_module("new await;").is_err());
    rejects("async function f() { new await; }");
}

#[test]
fn for_await_needs_an_async_context() {
    accepts("async function f() { for await (const x of []) {} }");
    rejects("for await (const x of []) {}");
}

// --- Grammar: patterns, for head, object methods, import forms ----------

#[test]
fn an_array_pattern_rest_may_be_a_pattern() {
    accepts("var [...[a, b]] = [1, 2];");
    accepts("var [...{ length }] = [1, 2];");
    accepts("([...[x]]) => x;");
    accepts("var [...rest] = [1, 2];");
}

#[test]
fn a_bare_pattern_in_a_for_head_is_a_for_of() {
    accepts("for ([a, b] of [[1, 2]]) {}");
    accepts("for ({ a } of [{ a: 1 }]) {}");
    accepts("for (const [a] of [[1]]) {}");
}

#[test]
fn an_object_member_modifier_accepts_any_key() {
    accepts("({ get 3() { return 1 } });");
    accepts("({ set 0(v) {} });");
    accepts("({ async *g() {} });");
    accepts("({ *g() {} });");
    accepts("({ get [k]() { return 1 } });");
}

#[test]
fn a_dynamic_import_may_name_the_defer_and_source_forms() {
    accepts("import.defer('a');");
    accepts("import.source('a');");
}

#[test]
fn a_rest_element_ends_a_binding_pattern() {
    accepts("var [...rest] = [1];");
    accepts("var {...rest} = {};");
    // A comma after a rest is an early error, in both forms.
    rejects("var [...rest,] = [1];");
    rejects("var {...rest,} = {};");
    rejects("var [...rest, extra] = [1];");
    rejects("var {...rest, extra} = {};");
    rejects("for ([...a, b] of [[1, 2]]) {}");
}

#[test]
fn new_cannot_apply_to_an_import_form() {
    rejects("new import.defer('a');");
    rejects("new import('a');");
    accepts("import.defer('a');");
}

#[test]
fn an_import_form_needs_its_specifier() {
    rejects("import.source();");
    rejects("import.defer();");
    accepts("import.source('a');");
}

#[test]
fn a_private_name_is_not_an_object_key() {
    rejects("({ #x() {} });");
    rejects("({ #x: 1 });");
    accepts("class C { #x; }");
}

#[test]
fn yield_is_not_a_unary_operand() {
    rejects("function* g() { void yield; }");
    rejects("function* g() { typeof yield; }");
    accepts("function* g() { void (yield); }");
}

#[test]
// --- `#`: hashbang, escaped private names, decorators --------------------

#[test]
fn a_hashbang_comment_is_skipped_at_the_start() {
    accepts("#!/usr/bin/env node\nvar x = 1;");
    accepts("#!/usr/bin/env node\n'use strict';\nvar x = 1;");
    rejects("var x = 1;\n#! node");
}

#[test]
fn a_private_name_may_use_an_escape() {
    accepts("class C { #\\u{6F}; m() { return this.#\\u{6F}; } }");
    accepts("class C { #\\u006F; }");
    accepts("class C { #o; m() { return this.#o; } }");
}

#[test]
fn a_private_name_may_be_a_unicode_name() {
    accepts("class C { #℘; }");
    accepts("class C { #ZW_\\u200C_NJ; }");
}

#[test]
fn a_decorator_before_a_class_or_a_member_parses() {
    accepts("@dec class C {}");
    accepts("@dec(1) class C {}");
    accepts("@ns.dec class C {}");
    accepts("class C { @dec m() {} }");
    accepts("class C { @dec static m() {} }");
}

#[test]
fn a_reserved_word_is_never_a_binding() {
    rejects("var break = 1;");
    rejects("var \\u{62}\\u{72}\\u{65}\\u{61}\\u{6b} = 1;");
    rejects("var { default } = {};");
    rejects("var { \\u{65}xtends } = {};");
    accepts("var let = 1;");
    accepts("var await = 1;");
    accepts("var { default: d } = {};");
}

#[test]
fn a_private_name_starts_with_an_identifier_start() {
    rejects("class C { #\\u200C; }");
    rejects("class C { #\\u200Dx; }");
    accepts("class C { #a\\u200Cb; }");
}

#[test]
fn an_escaped_reserved_word_is_still_reserved() {
    rejects("'use strict'; ({ m() { \\u0079ield; } });");
    rejects("function f() { 'use strict'; var \\u0065val = 1; }");
    accepts("var \\u0061wait = 1;");
}
