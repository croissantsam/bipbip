# ADR 0002 — M1 static document pipeline

Status: Accepted
Date: 2026-11-28

## Context

M1 requires loading a local fixture and rendering it: HTML parsing, DOM,
basic CSS, block layout, text rendering, and resize support — all through the
same engine path, with no browser-engine dependencies.

## Decision

- **New crates** for each stage, kept narrow and independently testable:
  `swiftforge-dom`, `swiftforge-html`, `swiftforge-css`, `swiftforge-text`,
  `swiftforge-layout`, `swiftforge-display`, `swiftforge-render`, and
  `swiftforge-page` (the end-to-end pipeline).
- **Single pipeline**: `swiftforge_page::load_html` is the only render path,
  used by both fixtures and (future) navigation. No fixture/benchmark shortcuts.
- **DOM**: arena of nodes with stable `NodeId` handles; index-based links.
- **HTML**: incremental tokenizer + pragmatic tree builder (implied
  html/head/body, void elements, rawtext, basic recovery). Documented gaps in
  `docs/standards/html.md`.
- **CSS**: tokenizer, selector matching (type/class/id/descendant), specificity
  cascade, inheritance. Support matrix in `docs/standards/css.md`.
- **Text**: a `Shaper` trait with a deterministic `BuiltInShaper` so layout and
  rendering are reproducible headlessly. CoreText can slot in later unchanged.
- **Layout**: block flow with word wrapping; distinct layout tree referencing
  DOM ids. Absolute positioning pass after build.
- **Render**: software RGBA rasterizer as the reference backend; Metal later
  implements the same display-list interface.
- **FFI**: added `sf_page_load_file`, `sf_page_load_url` (file:// only),
  `sf_page_set_viewport` (re-renders = resize), `sf_page_copy_pixels`,
  `sf_page_width/height`, `sf_page_node_count`, `sf_page_display_items`.
- **Shell**: `PageSurfaceView` blits engine pixels; `BrowserViewController`
  loads the bundled fixture and re-renders on layout/resize.

## Consequences

- The full pipeline is testable end-to-end and produces verifiable pixels
  (snapshot example confirmed card/h1/background colors render correctly).
- Text is not typographically accurate yet (deterministic shaper); this is a
  deliberate M1 tradeoff for reproducibility.
- Only `file://` navigation works; HTTP arrives in M3.
- 45 workspace tests pass; app builds and launches with the fixture rendered.

## Verification

- `cargo test --workspace` → 45 tests pass.
- Headless snapshot of the fixture shows expected colors in expected amounts.
- `xcodebuild` succeeds; app launches and renders (pixel buffer verified
  non-blank via screenshot color sampling).