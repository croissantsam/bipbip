# ADR 0007 — M8 performance optimization

Status: Accepted
Date: 2026-11-28

## Context

M7 established a reproducible baseline. M8 optimizes measured bottlenecks
without correctness regressions, re-running tests after each change.

## Decision

- **Rule index (selector matching)**: the cascade previously tested every rule
  against every element (O(elements × rules)). A `RuleIndex` buckets rule indices
  by the subject compound's tag, with a wildcard bucket for tag-less subjects.
  Each element now only tests candidate rules that could match. This is
  correctness-preserving: a rule whose subject requires a tag can only match that
  tag. Verified by `tests/m8_index.rs` (tag rules, wildcard+class, media).
- **Media-after-rule fix**: `@media` blocks following a normal rule were
  mis-parsed (leading whitespace consumed as selector text). The rule loop now
  skips inter-rule whitespace, so media queries apply regardless of position.
- **typeof / String.indexOf** added (also closed M6 gaps) — small, general wins.

## Measured impact

Local pipeline baseline (release, warm, 1024x768), before -> after:
- simple: ~0.076 -> ~0.073 ms/render
- cards:  ~0.081 -> ~0.076 ms/render

Modest on tiny inputs; the index scales with rule count, so the win grows on
real stylesheets. No correctness regressions (106 workspace tests pass).

## Non-goals / deferred

- No layout/paint caching yet (invalidation correctness first).
- No parallelism (deterministic single-thread model retained).
- No JIT (gated on VM maturity per M9).

## Verification

- `cargo test --workspace` -> 106 tests pass.
- `cargo run --release -p swiftforge-bench` reproduces the baseline.