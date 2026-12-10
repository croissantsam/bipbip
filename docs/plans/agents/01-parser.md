# Stream 01 — parser conformance (plan step 8, parser half)

Mission: make the HTML tree builder and the CSS parser follow the specs on the
constructs real pages use, so a page stops breaking for a reason that is not the
engine's design.

Own: `rust/crates/swiftforge-html/**`, `rust/crates/swiftforge-css/**`,
`docs/standards/html.md`, `docs/standards/css.md`.

Do not touch: `swiftforge-layout` (stream 02 owns geometry), `swiftforge-page`
(stream 02 and 08 own its new files), `swiftforge-webapi` (streams 04, 06, 07
own its new files), the FFI, the shell.

## Work, in this order

1. **Foster parenting.** A table or a cell opened inside a paragraph moves
   before it instead of closing it.
   Test: `swiftforge-html/tests/html.rs::a_cell_opened_inside_a_paragraph_is_moved_before_the_table`.
2. **Adoption agency.** `<b><i></b></i>` leaves no orphan element.
   Test: `swiftforge-html/tests/html.rs::a_misnested_bold_tag_closes_with_its_ancestor`.
3. **Namespaces.** A foreign element keeps its SVG/MathML namespace, and an
   unknown prefix on an attribute is dropped, not mis-nested.
   Test: `swiftforge-html/tests/html.rs::a_foreign_element_keeps_its_namespace_and_an_unknown_prefix_is_dropped`.
4. **`@container`.** A container query matches by the container's own width, not
   the viewport.
   Test: `swiftforge-css/tests/at_rules.rs::a_container_query_matches_by_the_containers_own_width`.
5. **`@property`, `@scope`, `@starting-style`** parse and are ignored or applied
   as documented, never silently half-applied. One test each, named for what it
   proves.
6. **The missing pseudo-elements**: `::marker`, `::placeholder` at the parser
   level (do not paint them; stream 02 paints). Test that the rule reaches the
   element it names and nowhere else.

## Commands

```sh
cargo test -p swiftforge-html
cargo test -p swiftforge-css
cargo test --workspace --no-fail-fast   # when a parser change crosses crates
```

## Done when

- Each test above passes through `swiftforge-html` / `swiftforge-css`'s normal
  parse path (not a hand-built DOM in the test).
- `docs/standards/html.md` and `css.md` rows name the tests; the ❌ rows that
  moved are deleted, not left behind.
- `cargo test --workspace --no-fail-fast` is green.

## Report the exact row text

Send the lead the new matrix rows for `compat.md` and `parity.md` (section 3.1
and 3.2). Do not edit those two files yourself.
