# Testing: run only what changed

Feedback time matters. Run the tests your change can break, not the whole
workspace. "The full suite" means `cargo test --workspace --no-fail-fast`, which
is what CI runs (`.github/workflows/ci.yml`). This page is the whole testing
contract; `AGENTS.md` points here and does not repeat the commands.

## Commands

| Task | Command |
| --- | --- |
| Build the engine static library + C header | `./scripts/build-engine.sh` |
| Build the macOS app | `./scripts/build-app.sh` |
| Build the engine and launch the app | `./scripts/run.sh` |
| Type-check the whole workspace (fast) | `cargo check --workspace` |
| Run the crates a change affects (normal case) | `cargo test -p a-crate -p b-crate --no-fail-fast` |
| Find what depends on a crate | `cargo tree -i -p swiftforge-css -e normal,build,dev` |
| Run the whole Rust test suite (before merge, CI) | `cargo test --workspace --no-fail-fast` |
| Run one crate | `cargo test -p swiftforge-js` |
| Run one test file | `cargo test -p swiftforge-host-tests --test events` |
| Run one test | `cargo test -p swiftforge-layout --test position a_fixed_box` |
| Score the WPT reftest subset | `./scripts/run-wpt.sh --subset css` |
| Judge one WPT reftest | `cargo run -p swiftforge-wpt -- --root /tmp/wpt css/css-color/color-001.html` |
| Run the macOS unit tests | `xcodebuild test -project macos/SwiftForge.xcodeproj -scheme SwiftForge` |
| Check a release binary's fail-closed path | `./scripts/smoke-release.sh` |

The engine build writes `rust/target/swiftforge/libswiftforge_ffi.a` and
`swiftforge_ffi.h`. `cbindgen` regenerates the header when it is installed.

Cross-cutting test knobs:

- Speedometer tests skip and pass when `/tmp/speedo` is absent (a mirror of the
  official suite, `git clone --depth 1 --branch release/3.1
  https://github.com/WebKit/Speedometer`). They do not fail without it.
- One suite: `SF_SPEEDO_ONLY=TodoMVC-jQuery cargo test -p swiftforge-bench
  --test speedometer_full -- --nocapture`.
- Croissant and React probes need `/tmp/croissant` and `/tmp/sfreact`
  (`./scripts/fetch-croissant.sh`, `./scripts/fetch-react.sh`) and skip
  otherwise.
- `swiftforge-js` has an optional `count-alloc` feature that counts allocation
  calls; it is off by default and used by the GC probes.
- WPT reftests need a checkout at `/tmp/wpt` (`SF_WPT_DIR`):
  `git clone --depth 1 --filter=blob:none --sparse
  https://github.com/web-platform-tests/wpt /tmp/wpt` then `git -C /tmp/wpt
  sparse-checkout set css fonts resources common dom web-animations images
  media html` — every directory a CSS test names with a root-absolute URL.
  Without the checkout the script writes no score and exits 2. Each file is one process of `wpt_reftest`, which loads the
  test and its reference through the engine's normal navigation and paint path.
  A file that declares no reftest link, or that waits for its own script
  (`reftest-wait`), is `unsupported` — never a pass.

## 1. Find the affected crates

1. Read `git status --porcelain` and `git diff` (staged and unstaged).
   Untracked files count as changes.
2. Map each changed path to its crate: the first directory under
   `rust/crates/` owns it.
3. Add every crate that depends on a changed crate, directly or transitively.
   `cargo tree -i -p <crate> -e normal,build,dev` lists the reverse
   dependencies; `cargo metadata` answers the same question when the tree is
   hard to read.
4. Add the test targets that read a changed non-Rust file (step 5).

A changed crate is not the whole answer. Downstream crates link its code, and
their tests break on a public type or a behaviour change.

## 2. Run the affected crates

One invocation for all affected packages:

```bash
cargo test -p swiftforge-layout -p swiftforge-page --no-fail-fast
```

`cargo nextest run -p <crate>` is faster when nextest is installed; it is not
installed in this checkout, and it never runs doctests, so the plain
`cargo test` commands in this file are the ones that work. Narrow the run while
you iterate: `cargo test -p swiftforge-layout --test position a_fixed_box`.
After a doc comment change on a public item, run
`cargo test --workspace --doc`.

## 3. What counts as a dependency

All four kinds count: normal, build, dev and proc-macro. Treat these as shared
too:

- A public type or trait in a crate's `lib.rs`, including `pub use`
  re-exports.
- The `swiftforge-ffi` surface (`sf_*`, the header): every Swift caller and
  every crate above it.
- The probes in `swiftforge-test-support`.
- A fixture in `fixtures/`.

## 4. Run the full suite when the change is global

The dependency graph cannot help with these. Run the full suite:

- Root `Cargo.toml`, `Cargo.lock`, `members` or `default-members`.
- `.cargo/config.toml` (`RUST_MIN_STACK`), the toolchain, `[profile.*]`,
  `[workspace.lints]`, a feature or version change in a shared dependency.
- `scripts/build-engine.sh`, the cbindgen setup, generated code,
  `swiftforge_ffi.h`.
- A crate many crates sit above: `swiftforge-js`, `swiftforge-dom`,
  `swiftforge-css`, `swiftforge-layout`, `swiftforge-page`.
- Anything whose reach you cannot state in one sentence. Uncertainty expands the
  scope; it never shrinks it.

## 5. Files that are not Rust

A build script, fixture, snapshot, resource, migration, config or generated file
can break a test that never names it. Search for the path or the fixture name,
take the packages that read it into the run.

## 6. Safety rules

- Do not skip a crate because you did not touch it. Skip it because nothing it
  links changed.
- A green `cargo check` is not a green test run. It proves the types, not the
  behaviour.
- Do not hide a failure with a filter, `--skip` or a narrower run. Fix the
  cause, or report it.
- A test that skips is not a pass: a suite that prints `SKIP` passed nothing.
  Name the ones that skipped.
- Run the full suite before you merge or release, even when the targeted run was
  green.

## 7. Keep the run fast

- Reuse `target/`. Do not run `cargo clean` to "be safe".
- Run `cargo clean` from time to time (for example when the disk fills up or
  the build acts strange). Do it between runs, never to hide a failure.
- Combine the affected packages into one command.
- Use `cargo nextest` and `sccache` when they are on the machine.
- Do not repeat a command that already passed on the same tree.
- Do not remove `RUST_MIN_STACK` (32 MiB in `.cargo/config.toml`) to shorten a
  run: the interpreter needs it.

## 8. Report what you ran

Every hand-off ends with this, in the reply or the final message:

- Changed crates, and changed files outside Rust.
- Affected crates you also tested, and why.
- The command you ran, and its result.
- Crates or tests you left out, and why.
- Skips and failures, named.
- The duration, when the run was long.
