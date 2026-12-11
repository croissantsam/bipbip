# 0075 — The page host's binding tests get their own crate

Status: accepted (2026-12-11). Implemented (2026-12-11): the 44 files of
`swiftforge-webapi/tests/` are `swiftforge-host-tests/tests/`, names unchanged,
and the host crate has no `tests/` directory. The family moves of ADR 0071 are
not affected: they carry on from move 2.

## Context

ADR 0071 queued seven family moves out of `swiftforge-webapi` and gave the
arithmetic that reaches the crate cap. Measured on 2026-12-11 after move 1,
the host crate is **30 111** lines: `src/` 17 881 and `tests/` 12 230. Rule 8
counts both.

Then the queue met a fact it had not measured: **every one of the 44 test files
drives `WebContext` or `WebState`** — 12 230 of 12 230 lines. Not one of them is
a unit test of a family. Each installs a family through the host and reads back
what a page sees. So the row of ADR 0071 that counts "the tests that move with
the family" counts nothing: a test that needs the host cannot live in a crate
that sits below the host. With the tests staying, the seven moves leave the
crate at 23 111 lines — still over the cap by 3 111, however many families
leave.

The alternative in ADR 0071 ("move the tests instead of the code") was rejected
because it seemed to need a second host. It does not: a crate that depends on
`swiftforge-webapi` drives the same `WebContext` through the same calls. The
second host was never needed; only a second package.

## Decision

**The host's binding tests move to `swiftforge-host-tests`, a crate with no code
of its own.** Its one responsibility is the acceptance suite of the page host:
install a family, read what the page sees. That is a responsibility, not a line
count: the file that grows with a family is the binding, and the test that grows
with it belongs beside the host.

- One test file per target, same names, same bodies. A test name is the
  contract (ADR 0051, 0052, 0053), so nothing is renamed.
- The crate sits at the same depth as the host, so the fixtures keep resolving:
  `include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures/media/…"))`.
- Its dev-dependencies are the seven crates the tests name: `swiftforge-webapi`,
  `swiftforge-js`, `swiftforge-html`, `swiftforge-net`, `swiftforge-origin`,
  `swiftforge-dom`, `swiftforge-editing`, `swiftforge-capture` and
  `swiftforge-media-codec`.
- `swiftforge-webapi` drops the dev-dependencies only its tests used
  (`swiftforge-media-codec`, and the duplicate `swiftforge-html` line).
- `docs/engineering/testing.md` changes one example: run one test file with
  `cargo test -p swiftforge-host-tests --test events`.

## Consequences

| Crate | `src` | `tests` | Total |
| --- | --- | --- | --- |
| `swiftforge-webapi`, before | 17 881 | 12 230 | 30 111 |
| `swiftforge-host-tests`, after | 10 | 12 230 | 12 240 |
| `swiftforge-webapi`, after | 17 881 | 0 | 17 881 |

The host crate is inside the cap today, before move 2. After the six family
moves still queued in ADR 0071 (5 967 lines of `src`), it is about 11 900, and
the queue no longer depends on any test leaving with a family.

- `cargo test -p swiftforge-webapi` runs no test now, because that crate has
  none: the command that proves the host is `cargo test -p swiftforge-host-tests`.
  CI runs the workspace, so its coverage does not change.
- The test crate is 12 230 lines against the same cap and stays there: it is a
  suite, not a family, and it grows only when a family grows.
- A family that moves later can take its own test file with it the day its crate
  declares the host facts the test needs; until then the file stays in
  `swiftforge-host-tests`, which is the honest place for it.

## Alternatives

- **Keep the tests in the host and move more families.** Measured: 23 111
  lines after all seven, over the cap. The families would be gone and the crate
  would still break rule 8.
- **Give each family crate its own host-free harness for its tests.** A second
  implementation of the host, in test form, for every family: the numbers would
  close and the coverage would drift from the real binding.
- **Count only `src/` against the crate cap.** That changes the rule, and the
  rule is written in one place for everyone; a change there is its own decision,
  not a side effect of this one.
- **Split the test suite by family into eight test crates.** Eight packages with
  one target each, for no edge that the build needs: `swiftforge-host-tests`
  already answers "where does a binding test go".
