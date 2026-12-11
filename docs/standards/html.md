# HTML support matrix (M1)

This is an incremental, spec-shaped subset — not a complete HTML5 parser.
"Supported" means there is a test in `swiftforge-html/tests/`; the row names it.

| Construct | Status | Notes |
|---|---|---|
| Elements / nesting | ✅ | Lowercased tag names |
| Attributes (quoted/unquoted) | ✅ | Boolean attrs supported (empty value) |
| Text nodes | ✅ | |
| Comments | ✅ | `<!-- -->` |
| Doctype | ⚠️ | Tokenized, ignored |
| Character references | ✅ | The standard's full name table (`src/entities.rs`, including the two-code-point names), the legacy names whose `;` is optional, and `&#`/`&#x` forms: `a_named_reference_outside_the_old_set_decodes_to_its_character`, `a_numeric_reference_decodes_a_supplementary_character`, `a_legacy_name_without_a_semicolon_still_decodes`, `a_numeric_reference_in_the_c1_range_uses_its_windows_1252_character` (`tests/char_refs.rs`) |
| Void elements | ✅ | br, img, input, meta, link, hr, … |
| Self-closing tags (`<rect/>`) | ✅ | `a_self_closing_tag_closes_only_foreign_content` (`tests/html.rs`): honoured inside `<svg>`/`<math>` (and on the `<svg>` start tag itself), ignored on HTML elements (`<div/>` stays open, as browsers do). `foreignObject` switches back to HTML |
| Implied html/head/body | ✅ | Minimal skeleton always created |
| rawtext (script/style) | ✅ | Content kept as text |
| End-tag mismatch recovery | ⚠️ | Pops to nearest match; unmatched ignored |
| Tables, forms, select | ⚠️ | Parsed as generic elements; a paragraph closes when a table or another block starts, and stray content is fostered in front of the table. No special content models (no `select`/`option` rules, no form validation); table layout and form controls are implemented downstream (`swiftforge-layout/src/tree/table.rs`, `swiftforge-webapi/src/forms.rs`) |
| Foster parenting / adoption agency | ✅ | `a_cell_opened_inside_a_paragraph_is_moved_before_the_table` (a `<p>` closes on a block start, and a `div` or text directly inside a `<table>` moves in front of it), `a_misnested_bold_tag_closes_with_its_ancestor` (`<b><i>x</b>y</i>` reopens the italic after the bold). Only the spec's formatting list is reopened, not every element |
| Attribute prefixes / namespaces | ⚠️ | `a_foreign_element_keeps_its_namespace_and_an_unknown_prefix_is_dropped`: `xlink:`, `xml:` and `xmlns:` are kept, an undeclared prefix is dropped instead of carried. The DOM records no namespace field, so an element's namespace is not stored; foreign content still closes on `/` |
| Fragment parsing in context | ✅ | `parse_fragment_in_context(input, context)` parses `innerHTML` content in its element's context: a `<tr>` parsed as `"table"` stays a row of a table instead of becoming a child of the body (`a_fragment_parsed_in_a_table_context_keeps_its_rows`, `the_body_context_still_returns_the_nodes_without_a_wrapper`, `tests/fragment.rs`). The fragment document's body holds the context element, and the parsed nodes are its children; content the table model fosters still lands before the context element. `parse_fragment` keeps the body-context shape |
| Incremental/streaming parse | ❌ | Whole-input parse |

Differential testing against a reference DOM is planned but does not embed any
browser engine in the product.