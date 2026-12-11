# Change workflow, parallel work, running commands, conventions, definition of done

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

Several agents and people work on this repository at the same time. Each one
works in its own folder, on its own branch, on files that nobody else edits.

### One worktree and one branch per stream

Create the folder from `main`, then work, build and test inside it:

```
git worktree add ../wt-parser -b wt-parser main
```

A worktree shares the same `.git` as the main checkout, so there is no second
copy of the history. Do not change branches in a folder another stream is using:
the work in progress would follow the wrong branch.

### One owner per file

Write the list of files the stream owns before the work starts. A file has one
owner. Never give the same file to two streams: two agents on one file is worse
than one agent waiting. A stream that needs a file another stream owns stops and
says so in its report.

These files belong to no stream. A stream asks the lead for a change there:

- `AGENTS.md`, `README.md`, `Cargo.toml` (workspace).
- `docs/standards/compat.md` and `docs/standards/parity.md`, which summarize
  every stream.
- `docs/decisions/**` and `docs/security/**`.
- `rust/crates/swiftforge-ffi/**`: one stream owns it, and that stream is named
  in `docs/plans/agents/README.md`.

A stream that needs a dependency adds **one** line to `Cargo.toml`, checks the
licence (`MIT OR Apache-2.0`) and names the change in its report.

`swiftforge-webapi` and `swiftforge-page` are shared by design. In those two, a
stream creates its own `src/<feature>.rs` and `tests/<feature>.rs` and does not
edit an existing file there unless its brief names the file.

### What a stream owns

A stream is a whole change: its failing test, the code that makes it pass, its
crate's tests and its matrix row. Keep linked work for the lead: one API change,
one refactor, one broken test.

Do not start an item that goes through a file over the limit. That file must be
split first (AGENTS.md rules 6 and 8), and the split is its own change.

### Who runs what

- When the work splits into parts that do not touch the same file, use
  subagents. Do not run in series what can run at the same time.
- Give each subagent one part: the files it owns, what it must not touch, and
  what to report. Never give two subagents the same file.
- Keep linked work for yourself.
- Read every report before you say the work is done. Run the check yourself; a
  subagent's report is not a result.

### Merge

Run the merge from the main checkout, never from a stream folder:

```
./scripts/merge-sessions.sh
```

It merges the session branches into the current branch, stops on a conflict and
leaves it for manual resolution, then builds. Edit the `BRANCHES` list in the
script when the set of streams changes. Merge in order when one stream changes
what "pass" means for the others.

The report format, the file ownership table and the ready, blocked and
decision-first lists are in `docs/plans/agents/README.md`.

## Running commands and scripts

Every command an agent runs, and every script it writes, follows these rules.

- **Always set a timeout.** Use 30 seconds for a simple transformation script
  and 120 seconds for a heavier operation. Never wait on a process for an
  unlimited time: stop it and report the failure.
- **Show the logs while the command runs.** Do not hide the output, and read the
  log of a background command before you say that it passed.
- **Check the exit code.** A command passes only when its exit code is 0. The
  risk is a pipeline that keeps the status of the last command only, not the
  pipe itself: `cmd | head` reports the status of `head` and hides a failure of
  `cmd`. A pipe is fine when the status of the first command survives, for
  example with `set -o pipefail` or `${PIPESTATUS[0]}`. Then `| head` and
  `| tail` are allowed. Without that, run the command on its own.
- **Make changes atomically.** Write the full new content, then replace the
  file in one step. Never leave a half-written file behind.
- **Read the diff after each transformation.** Run `git diff` on the files you
  touched and confirm that the change is the one you meant and nothing else
  moved.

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
