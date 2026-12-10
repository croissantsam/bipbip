# M7 — Speedometer 3.1 benchmark protocol & baseline

## Policy

SwiftForge does **not** fabricate or estimate a Speedometer score. An official
score is reported only after running the real, unmodified Speedometer 3.1 suite
through the engine with its workloads actually executing. Until compatibility is
sufficient (see `docs/standards/compat.md` gaps), the runner reports
`compatibility-gated` and emits a local engine throughput baseline instead.

## Running

Official suite (when available locally):

```sh
SPEEDOMETER_DIR=/path/to/speedometer-3.1 \
  cargo run --release -p swiftforge-bench --bin swiftforge-bench
```

Local pipeline baseline (no suite required):

```sh
cargo run --release -p swiftforge-bench --bin swiftforge-bench
```

Microbenchmarks (criterion):

```sh
cargo bench -p swiftforge-bench
```

## What the runner records

- Engine identity and build version
- Whether the official suite was found
- Compatibility gate status (why no official score, if gated)
- Local pipeline baseline: ms/render per case, iteration count, methodology
  (in-process, release, warm, single-threaded)

## Official report fields (filled only when the suite runs)

Per the instruction, a real run must record: total score + units, run count,
median and dispersion, per-workload results, crashes/skips, compatibility
limitations, CPU/GPU utilization, memory, build commit, hardware/OS, and
comparison methodology. These are intentionally left unpopulated while gated.

## M7 update — real suite code executed (reproducible)

The official Speedometer 3.1 suite was mirrored locally (entry + 9-module graph
+ the real TodoMVC ES5 app) and run through the engine via
`swiftforge-speedo <mirror-root>`. Real, reproducible measurements on the
suite's OWN code (release, warm, 1024x768, mean of 10):

| Measurement | Result |
|---|---|
| Real module graph (main.mjs deps) loaded | 9 modules in ~0.5 ms |
| Real TodoMVC ES5 library modules (6 of 7 files) load+exec | ~0.43 ms/run |
| Throughput | ~2300 module-set loads/sec |

Compatibility work done to reach this (all with tests): optional
chaining `?.`, nullish `??`, for-of, for-in, bitwise `& | ^`, shorthand object
properties, multi-var decls, comma in for-init, spread in calls, regex literals,
`window`/`globalThis` with global-write propagation, `querySelector(All)`,
`Array/String/Number/Boolean/RegExp` + DOM constructor globals, and recursive
ES-module graph loading with relative-specifier resolution + a file:// fetcher.

### Why this is NOT an official Speedometer score

At M7 the full interactive harness could not run honestly: it needs **iframes**
(loads each framework app in a frame), **requestAnimationFrame** (drives the
timed interactions), and **real async suspension** (the runner `await`s rAF and
timers), and the engine had none of them then; the app.js bootstrap also needed
a fuller DOM (document.location, node addEventListener, DOMContentLoaded).
Those have since landed and the real harness now runs: 17 of the 20 suites do
real work on the 2026-12-10 run, the two editor suites answer OK without doing
any, `React-Stockcharts-SVG` fails, and no full score is claimed. See
`docs/performance/speedometer-run.md`.

## Historical local baseline (pre-suite, M7)

Release build, in-process, warm, single-threaded, 1024x768 viewport:

| Case   | ms/render |
|--------|-----------|
| simple | ~0.076    |
| cards  | ~0.081    |

This is an engine throughput figure, **not** a browser benchmark score, and is
not comparable to Speedometer numbers.

## Anti-cheating

The harness loads and runs real workloads through the same engine path used for
browsing. It does not special-case benchmark URLs, suppress workload code, or
substitute synthetic results. If the engine cannot execute a workload, that is
reported as a compatibility failure, not hidden.