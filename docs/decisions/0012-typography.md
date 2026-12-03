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

**Inline content is laid out as styled runs, not as a string.** A paragraph used
  to fold its `<span>`, `<em>` and `<code>` children into one `String` measured
  and drawn in the block's face, so a bold span, a red link and a smaller note
  all came out like the paragraph around them. Layout now records the style of
  every stretch (`TextRunSpec`: byte range, font, colour, size), breaks words
  with the width of the runs they span, and splits each wrapped line at run
  boundaries into `TextPiece`s with their own offset, so the display list emits
  one `Paint::TextRun` per stretch. A line inside one run is still measured
  whole — kerning across it stays the shaper's — so an unstyled paragraph lays
  out exactly as before.

**A line is as tall as it needs to be, and `line-height` is honoured.** Line
spacing used to be a fixed 1.2 em that `line-height` never reached — it was
parsed onto the box and then ignored — so a paragraph declaring
`line-height: 2` looked exactly like one that did not, and a `2em` run inside a
paragraph was painted taller than its line and collided with the next. Each
`LineBox` now carries its own `height` and `baseline`: the height is
`line-height` (a unitless multiplier, a length, or 1.2 em for `normal`), grown
to `ascent + descent` when a run is taller than that, and the baseline sits
half-leading plus ascent below the line's top. Lines stack by their heights and
the text box is their sum, so mixed sizes cannot overlap.

## Consequences

- Tests: `swiftforge-text/tests/font_parsing.rs` (5, portable),
  `swiftforge-layout/tests/line_boxes.rs` (5 — a multiplier doubles the pitch, a
  multiplier and a px length agree, `line-height` inherits, a 32px run grows its
  line and the next starts below it, a plain paragraph keeps its height) and
  `swiftforge-page/tests/line_boxes.rs` (2 — painted baselines follow
  `line-height`, and the default pitch is still 1.2 em),
  `swiftforge-layout/tests/inline_runs.rs` (3 — the runs cover the text exactly,
  a line's pieces tile it and their widths add up, one face means one piece) and
  `swiftforge-page/tests/inline_runs.rs` (5 — a bold span inside a paragraph is
  painted bold, a coloured one keeps its colour, both survive wrapping without
  text being lost or duplicated, and a nested span inherits the italic it
  should),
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
- Styling is per run, not per character: `text-decoration` stays on the box, and
  a run cannot be split at a `::first-letter`-style boundary. Narrowing to a
  character range would need per-range selectors, which the cascade does not
  have.
- `line-height` is applied but not `vertical-align`: a `sub`/`sup` or a
  `vertical-align: middle` run is drawn on the line's baseline.
- No `@font-face` or downloadable fonts, no `font-stretch`, no variable-font
  axes, no `font-variant`/`small-caps`.
- `bolder`/`lighter` are read as 700/300, not relative to the inherited weight.
- On the system face only regular/bold/italic are reachable; intermediate
  weights (100–500, 800–900) round to the nearest of those. A named family gets
  the real weight through the descriptor.
