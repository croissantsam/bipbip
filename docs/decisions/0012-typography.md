# 0012 — The cascade's font reaches the drawn glyphs

Status: accepted (2026-12-03).

## Context

[0011](0011-platform-text-metrics.md) made layout measure text with the very
CoreText line the shell draws. It left one hole, and a visible one: the engine
always set the system UI font, regular weight. `font-family` and `font-weight`
were inherited by the cascade (`swiftforge-css/src/cascade.rs`) and then dropped
on the floor at layout, because the shaper's whole input was `(text, font_size)`.
A page asking for `font-family: Georgia` or `font-weight: 700` got neither, so
headings, `<b>`, quotes and code all looked alike — the widest gap left between
this engine and a browser's rendering.

## Decision

**The font is the pair the win32/GTK porters call a font description and CSS
calls three properties.** `swiftforge_text::FontSpec` is `{ family, weight,
italic }`; it is parsed once per box, carried on `LayoutBox.font`, copied onto
every `Paint::TextRun`, and shipped to the shell in the IPC frame and the
`sf_page_text_runs_json` payload. Nothing downstream re-reads CSS.

**Parsing is explicit and testable.** `parse_font_family` takes the first entry
of the CSS list (quotes stripped), maps the generic keywords to faces that ship
with macOS (`serif` → Times New Roman, `monospace` → Menlo) and the system
keywords to the system UI font (`""`). `parse_font_weight` accepts the keywords
and 1..=1000, clamped. `parse_font_style` reads `italic`/`oblique`. These are
pure functions with their own portable tests, so the parsing rules are pinned
without a text system.

**Both sides build the font with the same CoreText calls.** For a named family:
a `CTFontDescriptor` with `kCTFontFamilyNameAttribute` plus a traits dictionary
holding `kCTFontWeightTrait` (`(weight − 400) / 750`, so 400 → 0.0 and 700 → 0.4)
and `kCTFontSymbolicTrait` (bold/italic bits). For the system family: the system
UI font, then `CTFontCreateCopyWithSymbolicTraits` for its bold/italic faces.
`font_for` in `swiftforge-text/src/coretext.rs` and `TextRunAttrs.font` in
`PageSurfaceView.swift` are the same three branches — the argument that already
made metrics agree now makes faces agree.

**Bold reflows layout.** Because the width of a line is the width of the face it
is set in, `font-weight: 700` genuinely wraps earlier, and a monospace family
genuinely changes where the line breaks. That is the observable behaviour the
tests assert, rather than the font's name.

## Consequences

- Tests: `swiftforge-text/tests/font_parsing.rs` (5, portable),
  `swiftforge-text/tests/font_faces.rs` (6 — each compared against a line built
  from the *PostScript name* the face should have, a different CoreText entry
  point than the shaper's descriptor, so resolving the wrong face would show up),
  `swiftforge-layout/tests/font_properties.rs` (5 — the spec reaches the box,
  Menlo measures `i` and `W` alike, bold needs a second line at a width the
  regular line still fits), `swiftforge-page/tests/typed_text.rs` (3 — the run
  the shell receives names the face, and the page wrapped in it), and an
  end-to-end renderer test that the face survives the process split.
- The shaper's cache key now includes the spec, so a page alternating bold and
  regular text keeps its bounded cache.
- On a machine without CoreText the built-in shaper has one face: it ignores
  `font-family` and widens bold text by 3%, enough for a reflow test to mean
  something and honest about not being typography.

## Limits

- **Only the first family is used.** No per-glyph family fallback beyond the
  one CoreText does inside a line, so a later entry in the list never applies.
- **Font styling is per block, not per inline run.** Consecutive inline content
  is folded into one text stream measured and drawn with the block's face
  (`flush_inline_text`), so a bold `<span>` inside a paragraph still draws
  regular. Colour and `font-size` have the same limitation today; fixing it
  means laying out styled runs, not strings.
- No `@font-face` or downloadable fonts, no `font-stretch`, no variable-font
  axes, no `font-variant`/`small-caps`.
- `bolder`/`lighter` are read as 700/300, not relative to the inherited weight.
- On the system face only regular/bold/italic are reachable; intermediate
  weights (100–500, 800–900) round to the nearest of those. A named family gets
  the real weight through the descriptor.
