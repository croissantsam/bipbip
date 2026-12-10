# HTML support matrix (M1)

This is an incremental, spec-shaped subset — not a complete HTML5 parser.
"Supported" means there is a test in `swiftforge-html/tests/html.rs`.

| Construct | Status | Notes |
|---|---|---|
| Elements / nesting | ✅ | Lowercased tag names |
| Attributes (quoted/unquoted) | ✅ | Boolean attrs supported (empty value) |
| Text nodes | ✅ | |
| Comments | ✅ | `<!-- -->` |
| Doctype | ⚠️ | Tokenized, ignored |
| Character references | ⚠️ | `amp lt gt quot apos nbsp`, decimal/hex numeric |
| Void elements | ✅ | br, img, input, meta, link, hr, … |
| Self-closing tags (`<rect/>`) | ✅ | `a_self_closing_tag_closes_only_foreign_content` (`tests/html.rs`): honoured inside `<svg>`/`<math>` (and on the `<svg>` start tag itself), ignored on HTML elements (`<div/>` stays open, as browsers do). `foreignObject` switches back to HTML |
| Implied html/head/body | ✅ | Minimal skeleton always created |
| rawtext (script/style) | ✅ | Content kept as text |
| End-tag mismatch recovery | ⚠️ | Pops to nearest match; unmatched ignored |
| Tables, forms, select | ⚠️ | Parsed as generic elements; a paragraph closes when a table or another block starts, and stray content is fostered in front of the table. No special content models (no `select`/`option` rules, no form validation); table layout and form controls are implemented downstream (`swiftforge-layout/src/tree/table.rs`, `swiftforge-webapi/src/forms.rs`) |
| Foster parenting / adoption agency | ✅ | `a_cell_opened_inside_a_paragraph_is_moved_before_the_table` (a `<p>` closes on a block start, and a `div` or text directly inside a `<table>` moves in front of it), `a_misnested_bold_tag_closes_with_its_ancestor` (`<b><i>x</b>y</i>` reopens the italic after the bold). Only the spec's formatting list is reopened, not every element |
| Attribute prefixes / namespaces | ⚠️ | `a_foreign_element_keeps_its_namespace_and_an_unknown_prefix_is_dropped`: `xlink:`, `xml:` and `xmlns:` are kept, an undeclared prefix is dropped instead of carried. The DOM records no namespace field, so an element's namespace is not stored; foreign content still closes on `/` |
| Incremental/streaming parse | ❌ | Whole-input parse |

Differential testing against a reference DOM is planned but does not embed any
browser engine in the product.