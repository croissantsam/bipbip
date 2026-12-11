# JavaScript — reproducing

See `../js.md` for the legend (✅, ⚠️, ❌), the test
locations and the crate split. Update this file with the code.

```sh
cargo test -p swiftforge-js
cargo test -p swiftforge-webapi
cargo test -p swiftforge-page
```

Conformance is not measured yet: `scripts/run-test262.sh` runs every file of a
`test262` checkout (`SF_TEST262_DIR`, default `/tmp/test262`) through
`examples/test262_run.rs`, one process per file, and writes a dated score with
its gaps. There is **no published score**: the checkout is absent on this
machine, and the script then writes no score and exits 2, because a suite that
did not run is not a pass. Its own behaviour is checked on a synthetic tree
(a positive file, a throwing file, an unparsable file, two `negative:` files, an
`async` file, a `module` file): 4 pass, 2 fail, 1 unsupported.
