//! The bytecode tier against its oracle.
//!
//! Why: a second execution engine is only worth having if it cannot answer a
//! different value from the tree walker, and if a failure inside it reports
//! the same place. These tests run the same programs through both, so a
//! divergence is a failure here instead of a page that behaves differently
//! after a performance change.

use swiftforge_js::{bytecode, Context, Interpreter, Value};

struct NoCtx;

impl Context for NoCtx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn interpreter() -> Interpreter<'static> {
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    Interpreter::new(ctx)
}

/// Run a program on the tree walker: the oracle.
fn on_the_tree_walker(src: &str) -> swiftforge_js::Result<String> {
    let mut interp = interpreter();
    let program = swiftforge_js::parse(src).expect("parse");
    interp.run(&program).map(|v| v.to_string())
}

/// Compile and run a program on the bytecode tier.
fn on_the_bytecode_tier(src: &str) -> swiftforge_js::Result<String> {
    let program = swiftforge_js::parse(src).expect("parse");
    let chunk = bytecode::compile(&program).unwrap_or_else(|| panic!("not in the subset: {src}"));
    let mut interp = interpreter();
    interp.run_bytecode(&chunk).map(|v| v.to_string())
}

/// Programs whose every node is inside the subset: no literal object, array or
/// function, each with the answer it must give. The expected value is stated so
/// a corpus that both engines answer `undefined` cannot look like agreement.
///
/// The subset covers calls and member access, so the last entries exercise the
/// three shapes that matter: a native builtin, a method on a primitive (its
/// receiver is the string or number itself), and a user function declared at
/// the top level, which the walker's hoist instantiates and the chunk reaches
/// by name.
const CORPUS: &[(&str, &str)] = &[
    // Precedence, and a division that must not become integer arithmetic.
    ("1 + 2 * 3 - 4 / 2", "5"),
    // Declarations of all three kinds.
    ("let a = 1; const b = 2; var c = 3; a + b + c", "6"),
    // A block shadows an outer binding and stops existing after it.
    ("let x = 1; { let x = 2; x = x + 3; } x", "1"),
    // A while loop with a compound assignment: the shape the tier exists for.
    ("let i = 0; let s = 0; while (i < 100) { s += i; i = i + 1; } s", "4950"),
    // do-while runs its body once even when the test is false.
    ("let n = 0; do { n = n + 1; } while (n < 5); n", "5"),
    // A classic for: the parser's desugaring with a `let`, an update and a
    // NoScopeBlock around both.
    ("let s = 0; for (let i = 0; i < 10; i = i + 1) { s = s + i; } s", "45"),
    // `continue` must still run the for update, `break` must leave the loop.
    ("let s = 0; for (let i = 0; i < 10; i = i + 1) { if (i == 5) { break; } \
      if (i == 2) { continue; } s = s + i; } s", "8"),
    // Short circuit of `&&`, `||` and `??`, with a side effect after them.
    ("let n = 0; let a = false && (n = 1); let b = 0 || (n = 2); \
      let c = null ?? (n = 3); n", "3"),
    // Conditional and comma.
    ("let t = 0; let r = (t = 1, t > 0 ? 'yes' : 'no'); r + t", "yes1"),
    // String concatenation goes through the walker's ToPrimitive.
    ("'a' + 1 + true + null", "a1truenull"),
    // NaN is not equal to itself.
    ("let x = 0 / 0; (x == x) + '' + (0.1 + 0.2 == 0.3)", "falsefalse"),
    // Bitwise operators wrap into int32 and `>>>` shifts as unsigned.
    ("let v = -1; (v >>> 0) + (1 << 31) + (5 & 3) + (~0)", "2147483647"),
    // Unary operators, including `typeof` on a declared slot and `void`.
    ("-(-3) + (!0) + (typeof 1) + typeof void 0", "4numberundefined"),
    // A hoisted `var` keeps what an assignment gave it.
    ("var z; z = 5; z", "5"),
    // A global built-in is read through the same lookup the walker uses.
    ("1 + Infinity", "Infinity"),
    // An assignment expression's value is the value it stored.
    ("let a = 0; let b = (a = 7); a * 10 + b", "77"),
    // An assignment to an undeclared name creates a global binding.
    ("q = 4; q + 1", "5"),
    // A call to a native builtin.
    ("Math.max(1, 2)", "2"),
    // Arguments are evaluated left to right, and a call's result is a value.
    ("let a = 2; let b = 7; Math.max(a, b) * 2", "14"),
    // A dotted read of a builtin object, and `typeof` of a function value.
    ("Math.PI > 3", "true"),
    ("typeof Math.max", "function"),
    // A method call on a primitive: the receiver is the string itself, which is
    // what makes `toLowerCase` see neither `undefined` nor a wrapper.
    ("let s = 'ABC'; s.toLowerCase()", "abc"),
    ("let t = 'abc'; t.length", "3"),
    // A computed member read.
    ("let t = 'abc'; t[1]", "b"),
    // A call with no arguments, on a number.
    ("let n = 12; n.toString()", "12"),
    // A user function: a top-level declaration is hoisted into the global scope
    // before the first instruction, so the call above it finds the function.
    // Such a program declares nothing else: the callee runs on the walker, and
    // a top-level binding of the chunk lives in a frame slot it cannot see.
    ("function twice(n) { return n * 2; } twice(21)", "42"),
    ("later(2); function later(n) { return n + 1; }", "3"),
    // A function reads a top-level binding: the program keeps its bindings in
    // the global environment so the callee sees them.
    ("let n = 4; function f() { return n * 2; } f()", "8"),
    // A closure built from a function expression, and from an arrow.
    ("let f = function () { return 1; }; f()", "1"),
    ("let f = () => 1; f()", "1"),
    ("let n = 2; const f = () => n + 3; f()", "5"),
    ("let base = 10; const add = function (x) { return base + x; }; add(5)", "15"),
    // A closure that writes the binding it captured.
    ("let n = 1; const bump = () => (n = n + 1); bump(); bump(); n", "3"),
    // A member write: the assignment's value is the assignment's result.
    ("Math.bipbip = 5; Math.bipbip + 1", "6"),
    // A non-commutative compound assignment: `x <<= 3` is `x << 3`, not
    // `3 << x`. The addition cases above cannot tell the two apart.
    ("var y = 1; y <<= 3; y", "8"),
    ("let d = 10; d -= 4; d", "6"),
    ("let q = 32; q >>>= 3; q", "4"),
];

#[test]
fn the_bytecode_vm_agrees_with_the_tree_walker_on_the_corpus() {
    for (src, expected) in CORPUS {
        let program = swiftforge_js::parse(src).expect("parse");
        let chunk = bytecode::compile(&program)
            .unwrap_or_else(|| panic!("the corpus program left the subset: {src}"));
        // Without this the test could pass while the tier refused every
        // program and the comparison ran two empty runs.
        assert!(chunk.len() > 1, "chunk too small to be a run: {src}");
        let walker = on_the_tree_walker(src).expect("tree walker");
        assert_eq!(&walker, expected, "the oracle itself answers wrong on: {src}");
        let tier = on_the_bytecode_tier(src).expect("bytecode");
        assert_eq!(walker, tier, "the two engines disagree on: {src}");
    }
}

#[test]
fn a_loop_that_calls_a_function_agrees_with_the_tree_walker() {
    // The shape the tier exists for: a loop whose body calls something. The
    // call itself is not compiled — the callee runs on the walker — so this is
    // the test that the two engines agree about a call's result inside a
    // compiled loop, as well as about the loop.
    let src = "let i = 0; let s = 0; while (i < 10) { s = s + Math.max(0, i); i = i + 1; } s";
    let program = swiftforge_js::parse(src).expect("parse");
    let chunk = bytecode::compile(&program).expect("the loop and its call are in the subset");
    assert!(chunk.len() > 1, "a chunk too small to be a run");
    let walker = on_the_tree_walker(src).expect("tree walker");
    assert_eq!(walker, "45", "the oracle itself answers wrong");
    let tier = on_the_bytecode_tier(src).expect("bytecode");
    assert_eq!(walker, tier, "the two engines disagree on a loop that calls");
}

#[test]
fn a_method_call_sees_its_receiver_as_this() {
    // A method on a string is the case a missing `this` breaks: `get_member`
    // finds `toUpperCase` on the primitive, and the call must carry the string
    // itself, not `undefined`.
    let src = "let s = 'ab'; s.toUpperCase() + s.length";
    assert_eq!(
        on_the_bytecode_tier(src).expect("bytecode"),
        on_the_tree_walker(src).expect("tree walker")
    );
    assert_eq!(on_the_tree_walker(src).expect("tree walker"), "AB2");
}

#[test]
fn an_object_or_array_literal_keeps_the_program_on_the_tree_walker() {
    // These need the walker's own literal construction; the tier has no
    // instruction for them, so the program stays where it works.
    for src in ["let o = { n: 1 }; o.n", "let a = [1, 2]; a[0]"] {
        let program = swiftforge_js::parse(src).expect("parse");
        assert!(
            bytecode::compile(&program).is_none(),
            "this program must not be claimed by the tier: {src}"
        );
    }
}

#[test]
fn a_nested_block_scope_keeps_the_program_on_the_tree_walker() {
    // A program with a function keeps its bindings in one global environment,
    // and that environment cannot hold a block scope: `let x` in a block has to
    // shadow the outer `x`. Rather than run with different shadowing, such a
    // program stays on the walker.
    let src = "let x = 1; function f() { return x; } { let x = 2; } f()";
    let program = swiftforge_js::parse(src).expect("parse");
    assert!(
        bytecode::compile(&program).is_none(),
        "a nested `let` must keep the program on the walker"
    );
    assert_eq!(on_the_tree_walker(src).expect("tree walker"), "1");
}

#[test]
fn an_error_in_bytecode_carries_the_same_position_as_in_the_tree_walker() {
    // `ok` is a slot; `missingName` is not a binding in this program, so both
    // engines ask the same lookup and must report the same text — offset
    // included, which is the only position a runtime ReferenceError carries.
    let src = "let ok = 1;\nok + missingName;";
    let walker = on_the_tree_walker(src).expect_err("the tree walker must fail");
    let tier = on_the_bytecode_tier(src).expect_err("the bytecode tier must fail");
    assert!(
        walker.message.contains("missingName is not defined"),
        "unexpected walker error: {}",
        walker.message
    );
    assert!(
        walker.message.contains("offset "),
        "the position must be part of the message: {}",
        walker.message
    );
    assert_eq!(walker.message, tier.message);
}

#[test]
fn an_unsupported_construct_keeps_the_whole_program_on_the_tree_walker() {
    // A call is inside the subset now; a construction is not. One node outside
    // it still refuses the whole program, which is the rule this test guards.
    let program = swiftforge_js::parse("let t = new Date(0).getTime()").expect("parse");
    assert!(bytecode::compile(&program).is_none(), "`new` is outside the subset");

    // Not even one statement deep: a `try` in a loop body refuses the loop.
    let program = swiftforge_js::parse("let n = 0; while (n < 1) { try { n = 1; } catch (e) {} } n")
        .expect("parse");
    assert!(bytecode::compile(&program).is_none(), "a try is outside the subset");
}
