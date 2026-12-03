# 0011 — Text metrics come from the platform text system

Status: accepted (2026-12-03).

## Context

Until now the engine measured text with `BuiltInShaper`: every glyph advanced
exactly half an em, whitespace a quarter, ascent 0.8 em and descent 0.2 em. The
shaper was deterministic and dependency-free, which made layout tests
reproducible, but it described no real font. The Swift shell draws each text run
with CoreText in the system UI font, so the width layout reserved and the width
the user saw were unrelated: text overflowed its box, wrapped in the wrong
place, and sat on a baseline that no font uses.

The measurement is the input of everything downstream — line breaking, block
widths, `text-align`, hit-testing — so an estimate here is not a detail.

## Decision

The engine measures with CoreText itself, through a small hand-written FFI to
`CoreText`/`CoreFoundation` (no new dependency), in `swiftforge-text::coretext`:

- The font is `CTFontCreateUIFontForLanguage(kCTFontUIFontSystem, size, NULL)`,
  the exact font the shell asks for when it draws (`PageSurfaceView.swift`),
  with the same `Helvetica` fallback if the system font cannot be had.
- A `CTLine` is built from a `CFAttributedString` carrying that font, and the
  numbers come from CoreText: `CTLineGetTypographicBounds` for the width and
  ascent/descent, `CTLineGetOffsetForStringIndex` for every character's advance.
- Because the line is a CoreText line, font fallback is CoreText's: a CJK or
  emoji glyph is measured at the advance of the fallback font that will draw it.
- `Shaper` is unchanged; `swiftforge-text::PlatformShaper` is `CoreTextShaper` on
  macOS and `BuiltInShaper` elsewhere, and layout uses `PlatformShaper`. The
  built-in shaper stays for platforms without a text system and for tests that
  want deterministic numbers.
- Layout measures a **line**, not a sum of words: breaks are found by
  accumulating word advances, then each line is shaped once over its whole slice
  (`inline.rs::line_break`), so kerning inside the line and the space before the
  break are included. A `LineBox` carries the shaped ascent, and the display
  builder puts the baseline at that ascent instead of at 0.8 em.
- Shaping results are cached per `(text, size)` in a bounded map (4096 entries),
  so repeated words and re-layouts do not pay for a text-system call again.

## Consequences

- A line's computed width is the width CoreText draws, ascent and descent
  included; centring and wrapping land where the glyphs are.
- Tests: `swiftforge-text/tests/coretext_metrics.rs` builds an independent
  CoreText line (its own FFI, not the shaper's) and requires equality of width,
  ascent, descent and every per-character advance for Latin, accented, Cyrillic,
  CJK and emoji text at several sizes, plus the fallback and space cases;
  `swiftforge-layout/tests/real_text_metrics.rs` requires a laid-out line to be
  as wide as the shaper says, a wrapped line never to exceed its box, and eight
  `W`s to be more than twice as wide as eight `i`s;
  `swiftforge-page/tests/text_metrics.rs` requires a centred run to start at
  `(200 - drawn width) / 2` and the baseline to be the font's ascent.
- Cost: layout now calls the text system (µs per distinct string), where it used
  to multiply. The cache keeps this proportional to distinct text; a large
  paragraph still shapes once per line.
- What is still missing: no bidi/vertical text, no `@font-face`, and
  hit-testing still measures with the same line rather than per-glyph boxes.
  (CSS `font-family`/`font-weight`/`font-style` were missing from measurement
  when this was written; [0012](0012-typography.md) honours them.)
