# Suite stage budget — where a Speedometer suite's wall time goes

Step 0 of ADR 0050 (`docs/decisions/0050-execution-model-rewrite.md`). It
answers one question before the execution model is rewritten: is a slow suite
spending its time in script, in the DOM, in layout or in paint?

Command:

```sh
SF_STAGE_BUDGET=1 SF_SPEEDO_ONLY=<suite> \
  cargo test -p swiftforge-bench --release --test speedometer_full -- --nocapture
```

The line it prints is the attribution; the suite still runs through the
unmodified `benchmark-runner.mjs` and the verdict rules are untouched.

## 2026-12-10 — step 0: the slow suites are script-bound, and this harness never renders

Hardware: Apple M4, 10 cores, macOS. Release build, 1 iteration, one suite per
process. Sources: `HEAD` = `a690fc1cc685a2bacc3f705754e0bae8e867ac0f` plus this
change uncommitted. `/tmp/speedo` is Speedometer 3.1, branch `release/3.1`.

| Suite | wall | js | dom (ops) | style | layout | display | paint | outside script |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| TodoMVC-JavaScript-ES5 | 251.6 ms | **232.8 (92.5 %)** | 18.2 (6 566) | 0.0 | 0.0 | 0.0 | 0.0 | 0.6 |
| TodoMVC-jQuery | 1526.2 | **1319.8 (86.5 %)** | 205.6 (490 724) | 0.0 | 0.0 | 0.0 | 0.0 | 0.8 |
| TodoMVC-React-Complex-DOM | 1966.9 | **1956.5 (99.5 %)** | 9.8 (27 043) | 0.0 | 0.0 | 0.0 | 0.0 | 0.6 |
| TodoMVC-Lit-Complex-DOM | 5730.6 | **5714.2 (99.7 %)** | 15.8 (28 558) | 0.0 | 0.0 | 0.0 | 0.0 | 0.6 |

Later ES5 runs in the same session printed 280.3 / 258.9 / 20.8 ms and
325.2 / 300.8 / 23.6 ms, so the wall time spreads by up to 25 % on a suite this
short (other streams were building in this checkout). The shares, not the
milliseconds, are the result.

### Finding 1 — layout and paint are zero, by construction

`tests/speedometer_full.rs` never calls `render`: it drives the runner, the
clicks and the pumps, and reads the DOM afterwards. This page engine renders
only when the host asks it to, so **no frame of a suite is styled, laid out or
painted**, and the four-way split collapses to script and DOM.

The consequence is larger than the split: the totals in
`docs/performance/speedometer-run.md` are engine time, with no style, layout or
paint in them. A comparison with Chrome's number is not like for like — a
browser runs the same steps through a rendering frame. Style, layout and paint
have their own measurements on fixtures in `docs/performance/frame-stages.md`.

### Finding 2 — what is left is the script path, not the DOM

Between 86.5 % and 99.7 % of each suite's wall time is inside a script entry and
outside the DOM funnels. The DOM share is largest on jQuery, which is the suite
that reads and writes the most elements (490 724 host operations), and it is
still 13.5 %.

That rules out the first suspicion this plan was written against — that a slow
suite is slow because the page is big and the layout is heavy. It is slow because
the interpreter that runs it is slow. Step 1 (explicit frames and bytecode on
every program) and steps 3–4 (shapes and per-site caches) are aimed at exactly
this bucket.

The DOM cost per operation is 0.04 µs on jQuery (490 724 ops for 205.6 ms) and
0.6–2.8 µs on the others, so the per-operation host boundary is not where the
time is either; step 5 stays last.

### What the buckets mean, and what they do not

- **js** — time inside `run_script`, `run_module` or `dispatch` (outermost only),
  minus render time, minus DOM time. It therefore holds the interpreter, the
  event loop's own bookkeeping, the observer flush, promise draining and the
  garbage collector. It is "engine script work", not "JavaScript the page wrote".
- **dom** — the outermost `get_prop`, `set_prop`, `call_method` on a node and
  `DOMHandle::call`/`call_static`, from `swiftforge-webapi::timing`. A DOM call
  that runs a listener which calls DOM again is counted once, at the outer call.
- **style / layout / display / paint** — the `FrameStages` of every render,
  summed. Zero here because no render happened.
- **outside script** — wall time not inside any script entry: the harness's own
  work between steps. It is under 1 ms on all four suites.
- **The clocks are inside the measurement.** One clock read per script entry and
  two per outermost DOM operation. On jQuery that is about 1 M extra clock reads,
  under 50 ms against 1526 ms; the numbers above are what the instrumented run
  took, and are not comparable with the fifth run's figures, which are debug and
  un-instrumented.
- **Child frames are partial.** A nested document's DOM work lands in its
  embedder's DOM counter (the counter is thread-local), but its renders are not
  summed into the top page's totals.
- One machine, one iteration, one suite per process. No figure here is a
  Speedometer score.
