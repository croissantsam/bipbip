# 0044 — Product features get their own crate

Status: accepted (2026-12-10).

## Context

`swiftforge-page` is the rendering pipeline: HTML in, DOM, style, layout,
display list, pixels out, plus interaction and navigation. It was also holding
five features no pipeline needs: page zoom (`zoom.rs`), find in page
(`find.rs`), print to PDF (`print.rs`), reader mode (`reader.rs`) and the
dev-tools DOM snapshot (`devtools.rs`). Each one is a browser *product*
feature the shell shows a person, written against the page's public API
(`InteractivePage::viewport`, `text_runs`, `dom`, `content_height`, `render`).

Keeping them together had two costs. The crate map said "end-to-end pipeline",
so a reader looked for paint logic and found a PDF writer. And the crate grew
to 15 015 lines in 86 files, of which 720 lines and 5 modules had nothing to
do with rendering a document.

The features do not reach into the pipeline: none of them touches a private
field, and the pipeline does not call them. `a11y.rs` stays in
`swiftforge-page`, because the accessibility tree is built from the same
layout that paints, and `swiftforge-browser` reads it through the FFI.

**Update (2026-12-11):** the tree is now `swiftforge-a11y`, and the reason is
crate size, not the family. `swiftforge-page` neared the 20 000-line limit in
rule 8, and the tree is its loosest piece: it needs a document, a viewport size
and one CSP flag, which it takes through its own `PageSource` trait. The page
implements that trait and re-exports the types, so `swiftforge_page::a11y::…`
still names the same items and the tests did not move. The tree still lays out
the document it reads, so the original reason holds.

## Decision

**A new crate, `swiftforge-product`, owns them.** The five modules moved
verbatim (`git mv`), with their five integration files (`zoom.rs`,
`print.rs`, `find_in_page.rs`, `reader_mode.rs`, `devtools.rs`). The only edits
are `use` paths and Cargo manifests; no body, signature or test assertion
changed.

`swiftforge-page` keeps the pipeline and drops the five `pub mod` lines.
`swiftforge-ffi` and `swiftforge-renderer` add a path dependency on
`swiftforge-product`, because the find-in-page JSON and the renderer's
`find` command are its only cross-crate callers.

The dependency edge points one way: `swiftforge-product` → `swiftforge-page`.
Nothing in the pipeline may depend on a product feature, so a feature that
needs a new engine capability asks for it through the page's public API.

## Consequences

- `swiftforge-page` is 5 410 lines and answers one question again. Its public
  surface is the pipeline, interaction and navigation.
- 13 tests moved with the code (`cargo test -p swiftforge-product`). The page
  suite still passes (69 test binaries report `ok`, none failed), the FFI
  suite passes, and `cargo check --workspace --all-targets` is clean.
- A new product feature now has an obvious home, and adding one cannot push
  the pipeline crate past its line budget.
- The row in `docs/standards/parity.md` and the plan steps in
  `docs/plans/chrome-parity.md` cite the new test paths.

## Alternatives

- **Leave them in `swiftforge-page`.** No move, but the crate keeps two jobs,
  and the 1000-line rule pushes the next feature to split files the wrong way.
- **Put them in `swiftforge-ffi`.** The C ABI is a boundary, not a home for
  features; the FFI would gain a PDF writer and a text search.
- **One crate per feature.** Five crates with four lines of manifest each, and
  every consumer of one pulls five. Rejected as noise at this size.
