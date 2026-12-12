# JavaScript — reproducing

See `../js.md` for the legend (✅, ⚠️, ❌), the test
locations and the crate split. Update this file with the code.

```sh
cargo test -p swiftforge-js
cargo test -p swiftforge-webapi
cargo test -p swiftforge-page
```

Conformance runs in CI only. `scripts/run-test262.sh` sends every file of a
`test262` checkout through `examples/test262_run.rs`, one process per file, and
writes a dated score with its gaps beside the report (`<out>.tsv` holds the raw
verdicts). That is about 54 000 processes: on a laptop it makes the machine
unusable, so the script exits 2 unless `CI` is set. The job is `test262
conformance run` in `.github/workflows/ci.yml`. It does not run on a push: start
it by hand, or wait for the weekly schedule (Monday 06:00 UTC).

```sh
gh workflow run ci.yml            # then download the report
gh run download --name test262-report
```

The job copies the suite (`git clone --depth 1`), keeps running when files fail
— that is the expected score — and fails only when no score was written. The
`speedometer` and `cargo test` jobs are the local checks; test262 is not one.
`SF_TEST262_ALLOW_LOCAL=1` overrides the refusal on purpose.

The runner loads the Test262-defined bindings (`harness/assert.js`,
`harness/sta.js`), adds `harness/doneprintHandle.js` for `flags: [async]` so
`print` and `$DONE` work, then the file's own `includes`, in order. It runs a
file twice where the frontmatter allows both modes (sloppy, then
`"use strict";`), resolves `./name_FIXTURE.js` to the file next to a module
test, and settles microtasks and timers until `$DONE` prints its verdict. A
`flags: [raw]` file needs the `$262` host object, which the runner does not
provide, so it is reported `UNSUPPORTED` and never as a pass. A watchdog ends
one file after 10 s with `RESULT FAIL timeout`.

The run of **2026-12-11** on checkout `a0d14da6` is **12 706/53 998 (23.5 %)**
in CI on Linux, 32 `raw` counted apart, every file with a verdict. It predates
BigInt (ADR 0067) and the private-field parser work. A local macOS run of the
same checkout on **2026-12-12**, after the numeric-separator and `globalThis`
fixes (this script, 6 jobs, 5 min), gives **13 100/53 998 (24.3 %)**: 40 898
fail, 32 `raw`, 0 not run. The run before those two fixes gave 12 946. The
numbers are not a platform difference only: the engine changed in between. A
second run of the 2026-12-11 commit and suite gave 12 704, so the total moves
by a file or two under load and never more. `js.md` carries the score, its
failure split and the plan to 100 %. The CI run of 2026-12-12 on branch
`test262/numeric-separators` (run `48923009540`, test262 `022c08cb`, 53 999
files) gave **13 095 (24.3 %)**; the `test262 conformance run` job passed, and
the `cargo test --workspace` job failed on media, React and service-worker
tests that also fail on `main`.

The runner's own behaviour is checked on a synthetic tree (`test/language/`
with the harness copied in: a positive file, a throwing file, an unparsable
file, two `negative:` files, an `async` file and a `module` file): **5 pass,
2 fail, 0 unsupported** — the two failures are the throwing and unparsable
files, which is what they are for. A tree with no `harness/` makes every file
fail with `include assert.js`, not pass.
