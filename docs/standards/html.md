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
| Tables, forms, select | ⚠️ | Parsed as generic elements (no foster parenting, no special content models); table layout and form controls are implemented downstream (`swiftforge-layout/src/tree/table.rs`, `swiftforge-webapi/src/forms.rs`) |
| Foster parenting / adoption agency | ❌ | Not implemented |
| Full attribute/namespace rules (SVG/MathML) | ❌ | |
| Incremental/streaming parse | ❌ | Whole-input parse |

Differential testing against a reference DOM is planned but does not embed any
browser engine in the product.