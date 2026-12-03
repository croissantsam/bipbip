# Layout support matrix (M1)

"Supported" means there is a test in `swiftforge-layout/tests/layout.rs`.

| Feature | Status | Notes |
|---|---|---|
| Block flow (vertical stacking) | ✅ | |
| Inline text within a block | ✅ | Folded into parent lines (M1 simplification) |
| Width resolution | ✅ | `width` or fill containing block |
| Height (content) | ✅ | Sum of children; explicit `height` override |
| Margin / padding / border | ✅ | Content-box; affects position & size |
| Text wrapping | ✅ | Word-boundary wrap; line widths are measured on the whole line by the platform shaper (CoreText on macOS), so a wrapped line is as wide as it is drawn (ADR 0011) |
| Absolute positioning of children | ✅ | Single pass after build |
| Flexbox (row/column, single line) | ✅ | content-sized children |
| `display: none` | ✅ | removed from flow (zero size) |
| Replaced boxes: `<img>`, `<svg>`, `<iframe>` | ✅ | iframe default 300x150; its nested page is rendered separately and clipped to the box (tests in `swiftforge-page/tests/iframes.rs`) |

## Not supported

Flex wrap/grow/shrink/alignment, grid, floats, inline-block, inline formatting across element
boundaries, tables, sticky/fixed/absolute positioning, transforms, writing
modes, bidi, intrinsic sizing (min/max-content), margin collapsing.

These are staged for later milestones. Layout produces a tree of `LayoutBox`
referencing DOM `NodeId`s; a distinct layout tree is used (not the DOM).