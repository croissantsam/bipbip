# Stream 01 — parser conformance (plan step 8, parser half)

Mission: make the HTML tree builder and the CSS parser follow the specs on the
constructs real pages use, so a page stops breaking for a reason that is not the
engine's design.

Own: `rust/crates/swiftforge-html/**`, `rust/crates/swiftforge-css/**`,
`docs/standards/html.md`, `docs/standards/css.md`.

Do not touch: `swiftforge-layout` (stream 02), `swiftforge-page` (streams 02 and
08), `swiftforge-webapi`, the FFI, the shell.

## Status on 2026-12-10 — done

First round (already committed before it ran): foster parenting, adoption
agency, namespaces, `@container` matching, `@property`/`@scope`/`@starting-style`,
`::marker`/`::placeholder`.

Second round, all green in `swiftforge-css`:

| Item | Test |
|---|---|
| `::first-line`, `::first-letter`, `::selection` reach their box and nothing else | `tests/pseudo_elements.rs::a_first_line_rule_reaches_the_block_and_not_an_inline_span`, `a_first_letter_rule_reaches_the_block_and_leaves_its_text_colour_alone`, `a_selection_rule_reaches_a_text_holder_and_not_a_replaced_element` |
| `:target` and `:scope` | `a_target_rule_matches_only_the_element_the_url_names`, `a_scope_rule_matches_the_element_the_caller_named` |
| `@font-face` parsed; a family with no loadable face is dropped, so the next family applies | `a_font_face_that_never_loads_falls_back_to_the_next_family`, `a_family_no_font_face_declares_is_left_alone` |
| `@media (prefers-contrast)` and `(forced-colors)` | `a_prefers_contrast_query_follows_the_host_preference`, `a_forced_colors_query_follows_the_host_flag` |
| Character references: the standard's full name table, numeric and legacy forms, C1 mapping | `tests/char_refs.rs` (4 tests) |
| Fragment parsing in context (`parse_fragment_in_context`) | `tests/fragment.rs::a_fragment_parsed_in_a_table_context_keeps_its_rows`, `the_body_context_still_returns_the_nodes_without_a_wrapper` |

## Work, in this order

1. **`@container` on a live page.** `cascade_with_container` exists but only the
   tests call it, so a real page applies no container query. Needs a layout pass
   that reports each container's own box before the cascade. Agree the hand-off
   with stream 02 (it owns layout).
   Test: `swiftforge-page/tests/container_queries.rs::a_wide_container_applies_its_own_query_on_a_narrow_viewport`.
2. **`@font-face` loading.** The rule is parsed and a face that cannot load is
   dropped; nothing fetches a face yet. Fetching one needs the broker (stream
   05) and a decision on which font formats to accept.
3. **Parser gaps that still break pages**: `application/xhtml+xml`, and moving
   the `innerHTML` call sites to `parse_fragment_in_context` for table/template
   contexts (those files belong to `swiftforge-webapi`). One test each.
4. Painting `::first-line` and friends is stream 02's job, not this one's.

## Commands

```sh
cargo test -p swiftforge-css
cargo test -p swiftforge-html
```

## Done when

- Each test passes through the normal parse path, not a hand-built DOM.
- `docs/standards/{html,css}.md` name the new tests; a row that moved loses its ❌.
- Every touched file is inside the file limit (`docs/engineering/rust-guidelines.md`).
