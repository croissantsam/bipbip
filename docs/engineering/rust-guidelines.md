# Rust Engineering Guidelines

This page is the single source of truth for Rust engineering in SwiftForge: the
hard limits, the size targets, when to separate a crate and the rules for AI
agents. `AGENTS.md` points here and does not restate these numbers. To change a
number, change it here.

## Hard limits

- **A file stays under 1000 lines.** A new file must never reach it. Do not grow
  a file that is already over it; shrink it over time.
- **A crate stays under 20000 lines.** Count the crate's own `.rs` lines in
  `src/` and `tests/` with `wc -l`. Do not grow a crate that is already over it;
  shrink it over time.

These are rules 6 and 8 in `AGENTS.md`. A file or a crate that nears a limit is
split by responsibility (for example lexer, parser, evaluator), never by line
count, and a split never changes behaviour: the tests pass unchanged.

The targets below are not limits. They show that a file, a function or a crate
is already too large to keep growing.

## File size

- Target: 150–300 lines.
- Review above 500 lines.
- Strongly consider a refactor above 800 lines.
- Exclude generated files, fixtures and data files.
- Never split a file artificially: split by responsibility.

## Function size

- Target: 5–50 lines.
- Review above 80 lines.
- Strongly consider a refactor above 100 lines.
- Prefer a maximum of 5 arguments.

## Crate size

- Target: 5–15 source files.
- Review above 30 files.
- Evaluate a split above 50 files.
- Target: 1,000–3,000 lines.
- Review the architectural boundaries above 5,000 lines.

## Crate separation

Separate crates when:

- Responsibilities are independent.
- Dependencies are unrelated.
- Components can be tested independently.
- Modules evolve independently.
- Separation improves parallel development.

Do not split when:

- Modules are tightly coupled.
- The split would introduce a dependency cycle.
- The split adds unnecessary complexity.
- The only motivation is reducing line count.

Every crate must own one family and have a clear responsibility and a public
API. When a second family appears (a second API surface, a second VM), it gets
its own crate, and the dependency edge points one way (rules 7 and 8 in
`AGENTS.md`, ADR 0044, ADR 0047). A family that still reads the host state
object is debt: the map row names it and an ADR says what move removes it.

## AI development

- Inspect the workspace architecture before you create a crate.
- Reuse existing functionality.
- Minimize cross-crate dependencies.
- Keep implementation details private.
- Avoid unrelated refactoring.
- Justify an architectural change before you implement it.
- Follow this page; do not restate its numbers in another doc or in code.

## Testing

- Test the modified crates first.
- Test the affected dependents when necessary.
- Run integration tests when a shared interface changes.
- Run the full workspace suite before a major release.
- Never skip a relevant test merely to save time.

The commands and the dependency rules are in `docs/engineering/testing.md`, which
covers running only what changed. Do not restate them here.
