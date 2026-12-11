# Change workflow, parallel work, conventions, definition of done

`AGENTS.md` holds the non-negotiable rules; this page is the procedure that
follows them.

## How to change something

1. Find the owning crate in `crate-map.md`. Prefer a change inside it over a new
   crate.
2. Reproduce the behaviour with a failing test in that crate's `tests/`, named
   as a sentence (for example `a_fixed_box_offsets_from_the_viewport`).
3. Make the smallest general change. Do not special-case a site, a suite or a
   test URL.
4. Run the crate's tests, then the tests of every crate that depends on it (see
   `testing.md`). Run the full suite when the change is global or touches
   `swiftforge-ffi`.
5. Update the docs the change makes stale: the matrix row in `docs/standards/`,
   and — for a structural decision — a new ADR in `docs/decisions/` (next free
   number, never rewrite an accepted ADR; add a "Superseded by" line instead).
6. For shell work, build the app and confirm the window still launches.
7. When the work is done, write its state in the ADR it belongs to. Keep the
   accepted decision text as written and update the `Status:` line only: what is
   implemented, what is not, what comes next and what is dropped. A reader must
   know the state from that line alone. If the work has no ADR, put the same
   state in the `docs/standards/` matrix row. That entry is the definition of
   done, together with the checklist at the end of this page.

## Parallel work

- When the work splits into parts that do not touch the same file, use
  subagents. Do not run in series what can run at the same time.
- Give each subagent one part: the files it owns, what it must not touch, and
  what to report. Never give two subagents the same file.
- Keep linked work for yourself: one API change, one refactor, one test fix.
- Read every report before you say the work is done. Run the check yourself; a
  subagent's report is not a result.

## Conventions

- Rust: edition 2021, `unsafe_op_in_unsafe_fn = "warn"`, no `unwrap()` on
  user-controlled input, errors returned as `Result` or the FFI `SFStatus`.
- Public Rust API changes are noted in the crate's doc comments and in the
  standards page that lists the capability.
- Test names are lowercase sentences separated by `_`. A test's doc comment says
  why it exists, not what it does.
- Check the line count before you finish: `wc -l <file>` (rule 6,
  `rust-guidelines.md`).
- Doc comments explain the invariant or the trap. Do not restate the code.
- Docs are in English.
- Put scratch files in the system temp folder: `macos/DerivedData/` and `target/`
  are ignored by git.
- Commit messages: a lowercase area prefix and a short sentence, for example
  `js: keep a hoisted var when var x has no initializer`. One commit = one
  change.
- Do not add a dependency for what the workspace already has (see
  `Cargo.toml`). Note the licence (`MIT OR Apache-2.0`).

## Definition of done

- Rules 6 and 8 hold: every touched file and crate stays inside its hard limit
  in `rust-guidelines.md`, or the split is part of the change.
- The crate's tests and the tests of its dependents pass, the named test
  through the normal path exists, and the full suite passes before merge.
- `docs/standards/` matches the code, or the gap is stated explicitly, and the
  ADR `Status:` line says what is implemented, what is not and what comes next.
- No benchmark figure is claimed without a run and a recorded date.
- No unexplained formatting churn, no dead files, no generated files committed.
