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
| Implied html/head/body | ✅ | Minimal skeleton always created |
| rawtext (script/style) | ✅ | Content kept as text |
| End-tag mismatch recovery | ⚠️ | Pops to nearest match; unmatched ignored |
| Tables, forms, select | ❌ | Parsed as generic elements |
| Foster parenting / adoption agency | ❌ | Not implemented |
| Full attribute/namespace rules (SVG/MathML) | ❌ | |
| Incremental/streaming parse | ❌ | Whole-input parse |

Differential testing against a reference DOM is planned but does not embed any
browser engine in the product.