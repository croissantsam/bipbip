# 0015 — `padding` and `margin` shorthands set four sides

Status: accepted (2026-12-03).

## Context

`padding: 10px` worked, but `padding: 0 20px` — the form nearly every real page
uses — had no effect at all, and neither did `margin: 0 auto`. Two separate bugs
made that happen:

1. **The value parser dropped the declaration.** `parse_value` tried the unit
   suffixes (`px`, `rem`, `em`, `%`) with an early `return` inside the `if let`.
   A multi-token value ending in a unit, like `0 20px`, matched the suffix, failed
   to parse as a number, and returned `None` — so the declaration was discarded
   before the cascade ever saw it. The result was indistinguishable from the
   property being unsupported.
2. **Nothing expanded the shorthand.** `ComputedStyle` kept a single `padding`
   value, and layout's `spacing()` applied it to all four sides. Even a shorthand
   that survived parsing would have set all sides to the first number.

`margin: 0 auto` was doubly broken: it needs both the two-value expansion and the
`auto` longhand that block layout reads to centre a box.

## Decision

**A failed unit parse falls through.** `parse_value` only returns a length when
the number actually parses; otherwise the text continues to the keyword fallback
and becomes `Value::Ident("0 20px")`. Nothing is silently dropped.

**Shorthands expand as they are applied.** `apply_declaration` recognises
`padding` and `margin` and writes `-top`, `-right`, `-bottom`, `-left` following
the CSS order (one value for all, two for top/bottom and left/right, three for
top, left/right and bottom, four clockwise from the top). Expanding at the point of
application — rather than in one pass at the end — keeps source order correct: a
longhand written after the shorthand overrides just its side, and a shorthand
written after a longhand overrides all four. The shorthand value itself is kept
too, so anything reading `padding` still sees something sensible.

## Consequences

- Tests: `swiftforge-layout/tests/box_shorthand.rs` (3 — two values set left and
  right and come out of the content width, three values pick their sides, a
  longhand after the shorthand wins while the other sides keep it) and
  `swiftforge-page/tests/box_shorthand.rs` (1 — `margin: 0 auto` centres a 100px
  block in a 300px viewport, in pixels). The table border test now uses
  `padding: 0 20px` instead of longhands, which is what it was working around.
- Every multi-value declaration that used to vanish now reaches the cascade,
  including ones this engine does not act on yet (`border-radius: 10px 20px`),
  which now parse instead of silently disappearing.

## Limits

- Only `padding` and `margin` are expanded. `inset`/`top/right/bottom/left` as a
  shorthand, `border-width`, `border-radius` with several values and
  `border-style`/`border-color` lists still take a single value or none.
- A shorthand that mixes units (`padding: 1em 8px`) expands correctly; one that
  contains `calc()` is split on whitespace, so a `calc()` with spaces inside does
  not survive the split.
- `padding`/`margin` still do not accept the `inherit`/`initial` keywords per
  side; those are handled only as whole-property keywords, before expansion.
