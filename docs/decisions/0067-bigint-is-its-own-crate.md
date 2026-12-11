# 0067 — `BigInt` is its own crate, and the value model carries it

Status: accepted (2026-12-11). Implemented the same day: literals, operators,
`BigInt()`, `toString(radix)`, `valueOf` and `asIntN`/`asUintN`, with named
tests. `BigInt64Array`/`BigUint64Array` are not part of this ADR and stay open.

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
- Still absent, and named in the matrices: `BigInt64Array`/`BigUint64Array`
  (so `i64` atomics and bigint typed arrays are missing), `BigInt` boxing
  through `Object(1n)`, and `new BigInt()`, which this engine does not refuse.
