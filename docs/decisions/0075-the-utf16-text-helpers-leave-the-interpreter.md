# 0075 — The UTF-16 text helpers leave the interpreter

Status: accepted (2026-12-11). Implemented: `swiftforge-js-text` owns the UTF-16
helpers, the ASCII cache and the radix formatter, and `runtime/strings.rs`
re-exports them. Not done: `runtime/builtins` and `runtime/generator` still need
a native-function type that names no interpreter.

## Context

ADR 0074 left `swiftforge-js` at 26 290 lines, 6 290 over rule 8.
`runtime/strings.rs` (421 lines) held two responsibilities in one file:

- **UTF-16 text semantics** — `length` in code units, the unit at an index, a
  slice by units, the character index of a unit offset, and the ASCII cache that
  keeps those O(1) on the strings a page holds. It names no `Value` and no
  interpreter: the input is `&str` or `Rc<str>`, and the only state is the
  per-thread cache.
- **`Value` glue** — the regex `lastIndex` rule, `exec`'s match array, the named
  groups, and a percent decoder. Every one of them reads `Value`, `Object` or
  the regex engine.

The first half is a family of its own, with an API surface a caller can name.

## Decision

**A leaf crate leaves:**

| Crate | Lines | What it owns in one line | Its dependencies |
| --- | --- | --- | --- |
| `swiftforge-js-text` | 255 | UTF-16 length, indexing, slicing and radix text | none |

`swiftforge-js` → `swiftforge-js-text`. The surface is one list at the crate
root; the modules behind it are private, as in `swiftforge-js-intl`.

**What moved.** `utf16_len`, the `_rc` variants over a shared string, `utf16_char_at`,
`utf16_code_point_at`, `utf16_slice`, `utf16_offset`, `chars_slice`,
`char_index_of_utf16`, `utf16_to_byte`, the ASCII cache, `fmt_number_pub` and
`format_radix`.

**What stayed.** `runtime/strings.rs` keeps the `Value` half — `is_regexp`,
`regex_source_and_flags`, `last_index_of`/`set_last_index`, `scan_start`,
`regex_replace`, `regex_exec`, `match_array`, `named_groups`, `string_prop`,
`percent_decode` — and re-exports the moved names, so every
`crate::runtime::…` path still resolves.

**One dead helper went.** `utf16_unit_at` had no caller (`cargo check` reported
it as dead code); the shared-string variant is the one the interpreter uses.

## Consequences

- `swiftforge-js` is **26 077** lines (`src/` 19 469 + `tests/` 6 608); the
  residual against rule 8 is **6 077**.
- `swiftforge-js-text` is 255 lines over 3 files; the largest is `utf16.rs` at
  200, so rule 6 holds.
- Tests: `cargo test -p swiftforge-js --test strings_and_encoding` passes 7 and
  `--test gc` passes 13, with no assertion changed.
- The cap still needs `runtime/builtins` (4 146) and `runtime/generator`
  (2 376). Both build `Function::Native`, and
  `NativeFn = Box<dyn Fn(&mut Interpreter, …)>` names the interpreter, so a
  moved crate would have to depend on `swiftforge-js` while `swiftforge-js`
  calls it — a cycle. The next step is a native-function type over a host
  trait, and it needs its own ADR.

## Alternatives

- **Move all of `runtime/strings.rs`.** The regex glue reads `Value`, `Object`
  and `Rc<RefCell<…>>`, so the crate would depend on `swiftforge-js` while
  `swiftforge-js` calls it — a cycle.
- **Move `runtime/builtins` now.** Same cycle: every built-in is a
  `NativeFn`.
- **Leave the helpers in `swiftforge-js`.** Same lines, same crate, and the
  residual stays at 6 290.
