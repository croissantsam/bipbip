# Stream 09 — stop a suite that does nothing from counting as a pass

Mission: the Speedometer test reports OK for a suite whose steps did nothing.
Two editor suites are the proof (`docs/performance/speedometer-run.md`, section
2026-12-10): the frame never builds an editor, `Editor-TipTap`'s click listeners
throw, and both suites still answer OK with two timings.

Own: `rust/crates/swiftforge-bench/**`, `docs/performance/speedometer-run.md`.

Do not touch: any engine crate, the `/tmp/speedo` mirror, the shell.

## Why it happens (measured)

- `resources/tests.mjs` gives each editor suite exactly 2 subtests.
- The suite's buttons attach their listeners in the page's own module script.
  In our engine the frame stays at 63 (`CodeMirror`) and 61 (`TipTap`) nodes,
  with zero editor elements, before and after both steps.
- `TipTap`'s listeners throw: `Schema is missing its top node type ('doc')` and
  `TypeError: undefined is not a function`.
- The official runner never listens for uncaught errors, so a throwing listener
  cannot fail a step. The harness inherits that hole.

## Work

1. **Fail a suite whose console recorded an uncaught listener error.** The
   engine already reports them as `[uncaught] click listener: …` in
   `page.console_output()`; today that text is printed only after a failure.
   Use it as a failure condition.
   Test (no `/tmp/speedo` needed):
   `rust/crates/swiftforge-bench/tests/speedometer_reporting.rs::a_step_whose_listener_throws_is_not_a_pass`
   — a synthetic suite with a button whose `onclick` throws; the report must be
   `ok == false` and carry the error text.
2. **Record the subtest count against the suite's own declaration.** A suite
   that declares 2 and records 2 is not suspicious; one that records fewer is.
   The report line prints `tests=N/expected` so a reader sees it.
3. **Re-run the whole suite** and write a new dated section in
   `speedometer-run.md` with the new counts. Expect: the two editor suites turn
   **red with the throw as the reason** (that is the correct result), and the
   real count is stated honestly. Do not restore an OK by weakening the check.
4. **Keep the existing honesty rules:** a skipped suite is not coverage, no
   score without 20 of 20, no site or suite special case.

## Commands

```sh
cargo test -p swiftforge-bench --test speedometer_reporting
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

## Done when

- The synthetic test fails before the change and passes after.
- The new full run's section is dated, lists every suite with `tests=N/expected`
  and its result, and says in its own words why each failure failed.
- No threshold or heuristic hides a suite that did work.
