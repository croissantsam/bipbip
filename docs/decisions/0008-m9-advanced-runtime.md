# ADR 0008 — M9 advanced runtime

Status: Accepted
Date: 2026-11-28

## Context

M8 optimized the engine. M9 covers advanced runtime concerns: GC, inline caches,
profiling, and optimization tiers — gated on correctness and measurement, with no
JIT until the VM is mature (per the instruction).

## Decision

- **Profiling/telemetry**: a `Profile` struct on the interpreter counts evals,
  calls, member gets/sets, and inline-cache hits/misses. Exposed via
  `Interpreter::profile()` and `InteractivePage::profile_report()` for
  observability. Cheap, allocation-free counters.
- **Monomorphic inline cache**: a single-entry (object-ptr, key) -> value cache
  for plain-object property reads short-circuits repeated monomorphic access.
  Correctness is preserved by a **write barrier**: any `set_member` to the cached
  object invalidates the entry, so mutations are always observed. Array element
  writes and host objects bypass the cache. Verified by `tests/m9.rs`
  (fresh-value-after-mutation, miss-then-hit, counters, missing props).
- **GC**: retained Rc/arena ownership (no tracing GC). A tracing/generational
  collector is deferred — correctness and measurable benefit first; the current
  model has no finalizers and no GC pauses to measure.
  > Superseded in part by ADR 0042: a bounded trial-deletion cycle collector now
  > reclaims unreachable cycles on top of reference counting. There is still no
  > tracing heap and no finalizer.
- **Optimization tiers / JIT**: explicitly deferred. No native codegen. The gate
  (per instruction) is a correct, measured VM with workload baselines, which M7
  established.

## Consequences

- Property access on hot monomorphic objects is faster and observable; profiling
  counters make bottlenecks visible without external tools.
- The IC is intentionally minimal (1 entry); polymorphic sites fall back to the
  map lookup. No shape/hidden-class system yet.
- Memory management remains reference-counted (plus the cycle collector of
  ADR 0042); no GC tuning is claimed.

## Verification

- `cargo test --workspace` -> 111 tests pass (m9: IC correctness + profiling).
- Baseline still reproducible via `swiftforge-bench`.