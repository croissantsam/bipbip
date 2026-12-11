# 0067 — `BigInt` is its own crate, and the value model carries it

Status: accepted (2026-12-11). Implemented the same day: literals, operators,
`BigInt()`, `toString(radix)`, `valueOf` and `asIntN`/`asUintN`, with named
tests. `BigInt64Array`/`BigUint64Array`, `Object(1n)` and the `new BigInt()`
refusal landed afterwards; see "Follow-up" at the end.

## Context

`Value` had no integer wider than a `f64`. That made `1n` a parse error (4 238
test262 files ended on the `n` suffix), made `typeof x === 'bigint'` impossible
to answer honestly, and left WebAssembly's `i64` crossing the JS boundary as a
rounding `number`. A page that reaches for `BigInt` — a timestamp in
nanoseconds, a 64-bit identifier, money in minor units — got a `ReferenceError`.

Arbitrary-precision arithmetic is a family of its own: it has no value, no host
and no interpreter, and its algorithms (limb addition, Knuth division,
two's-complement bit operations, radix printing) are tested on their own.

## Decision

**`swiftforge-js-bigint` owns arbitrary-precision integers.** A leaf crate with
no dependency, like `swiftforge-js-regex` (ADR 0053): a magnitude of 32-bit
limbs, little-endian, with no high zero limb, plus the arithmetic, the bit
operations, `asIntN`/`asUintN` and radix text. It exposes `BigInt` and nothing
about JavaScript, so `swiftforge-js` depends on it and it depends on nothing.

**The value model carries the type.** `Value::BigInt(Rc<BigInt>)`: a copy is a
refcount bump, and a BigInt is immutable, so a structured clone shares it.
`swiftforge-js/src/runtime/bigint.rs` holds the rules a page sees — the
`TypeError` a mix with a `Number` raises, the `RangeError` a zero divisor or a
negative exponent raises, `1n == 1`, `+` still concatenating with a string — in
one place, reached from `apply_binary`/`apply_unary`.

**A big integer holds at most 2^21 bits.** A shift or a power past it answers
`RangeError` instead of trying to allocate. The cap lives in the crate, not in
the interpreter.

**The bytecode tier leaves a program with a BigInt to the walker.** The compiler
already refuses what it cannot carry, all-or-nothing per program, so a BigInt
literal is one more refusal and never a second semantics.

## Consequences

- `swiftforge-js` is `Value`'s owner, so it grows by the variant, the operator
  hooks and the builtin install. It was already past the crate cap before this
  ADR; the moves that pay that debt are unchanged (`ADR 0053`).
- A worker's `postMessage` carries a BigInt as its decimal digits
  (`Plain::BigInt`), because the two realms share no allocator; the other realm
  rebuilds it with `Value::bigint`.
- `JSON.stringify` refuses a value that holds a BigInt with the `TypeError` JS
  defines, instead of writing a number that lost its precision.
- Still absent, and named in the matrices: a `BigInt64Array` over a
  `SharedArrayBuffer`, so `i64` atomics are missing.

## Follow-up (same day)

`BigInt64Array` and `BigUint64Array` landed in `runtime/builtins/typedarray.rs`:
the two classes keep `Value::BigInt` elements, a store keeps the low 64 bits and
refuses a number as `ToBigInt` does, and `DataView` reads and writes the same
bytes with `getBigInt64`/`getBigUint64`/`setBigInt64`/`setBigUint64`
(`tests/bigint.rs::a_bigint_typed_array_holds_a_whole_64_bit_integer`,
`a_bigint_typed_array_store_wraps_and_refuses_a_number`,
`a_data_view_reads_and_writes_a_bigint`). `Object(1n)` now boxes into a wrapper
whose prototype is `BigInt.prototype`, so `Object.getPrototypeOf(Object(1n)) ===
BigInt.prototype` and `Object(1n) instanceof BigInt` hold; the prototype carries
`toString`/`toLocaleString`/`valueOf`/`constructor`, the primitive falls back to
it for any other name, and `new BigInt(1)` is a `TypeError` while `BigInt(1)`
still converts (`a_bigint_has_a_prototype_object`, `object_boxes_a_bigint`,
`new_is_refused_and_a_plain_call_still_converts`).
A shared big-integer view stays out of scope: an `Atomics` operation is written
with `f64` values, so `new BigInt64Array(sharedBuffer)` is refused instead of
answering a wrong element.

WebAssembly's `i64` now crosses the boundary as a `BigInt`, which the value
model made possible: a parameter takes one (a number is a `TypeError`), a result
and an exported `i64` global answer one, and a host function imported for an
`i64` parameter reads one and returns one
(`swiftforge-wasm/tests/wasm.rs::an_i64_crosses_the_boundary_as_a_bigint`,
`an_i64_argument_that_is_a_number_is_refused`,
`a_host_function_imported_for_an_i64_parameter_reads_a_bigint`).
