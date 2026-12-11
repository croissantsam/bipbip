# JavaScript — reproducing

See `../js.md` for the legend (✅, ⚠️, ❌), the test
locations and the crate split. Update this file with the code.

```sh
cargo test -p swiftforge-js
cargo test -p swiftforge-webapi
cargo test -p swiftforge-page
```

Conformance: `scripts/run-test262.sh` runs every file of a `test262` checkout
(`SF_TEST262_DIR`, default `/tmp/test262`) through `examples/test262_run.rs`,
one process per file, and writes a dated score with its gaps beside the report
(`<out>.tsv` holds the raw verdicts).

```sh
git clone --depth 1 https://github.com/tc39/test262 /tmp/test262
./scripts/run-test262.sh --out /tmp/test262-$(date +%F).md
```

The runner loads the Test262-defined bindings (`harness/assert.js`,
`harness/sta.js`), adds `harness/doneprintHandle.js` for `flags: [async]` so
`print` and `$DONE` work, then the file's own `includes`, in order. It runs a
file twice where the frontmatter allows both modes (sloppy, then
`"use strict";`), resolves `./name_FIXTURE.js` to the file next to a module
test, and settles microtasks and timers until `$DONE` prints its verdict. A
`flags: [raw]` file needs the `$262` host object, which the runner does not
provide, so it is reported `UNSUPPORTED` and never as a pass. A watchdog ends
one file after 10 s with `RESULT FAIL timeout`.

The run of **2026-12-11** on checkout `a0d14da6` is **12 701/53 998 (23.5 %)**,
32 `raw` counted apart, every file with a verdict. `js.md` carries the score
and its failure split.

The runner's own behaviour is checked on a synthetic tree (`test/language/`
with the harness copied in: a positive file, a throwing file, an unparsable
file, two `negative:` files, an `async` file and a `module` file): **5 pass,
2 fail, 0 unsupported** — the two failures are the throwing and unparsable
files, which is what they are for. A tree with no `harness/` makes every file
fail with `include assert.js`, not pass.
