# ADR 0006 — M5 modern CSS

Status: Accepted
Date: 2026-11-28

## Context

M4 added modern JS. M5 requires modern CSS for real layouts: custom properties,
flexbox, media queries, positioning, and pseudo-classes, plus cascade hardening.

## Decision

- **CSS variables**: `--name` declarations are parsed as `Raw` values and inherit
  down the tree. `var(--name, fallback)` is parsed to `Value::Var` and resolved
  during cascade against the element's custom properties (with fallback, and
  invalid-at-computed-value removal when unresolved). Raw custom-property values
  are re-parsed when substituted.
- **Flexbox**: `BoxKind::Flex` with a `flex_column` flag. `build_flex` sizes
  children to content (or explicit width/height) and `position_flex` places them
  along the main axis. Single-line only (no wrap/grow/shrink/alignment).
- **Media queries**: `@media (min-width/max-width: Npx)` parsed into
  `Rule.media`; `cascade_with_viewport` evaluates them against the viewport
  width. The page pipeline passes the live viewport width.
- **Pseudo-classes**: `:root`, `:first-child`, `:last-child` match; unsupported
  pseudo-classes never match (documented). Selector tokenizer no longer inserts a
  space after `:` so `:root` parses as one compound.
- **`display: none`**: produces a zero-size box removed from flow.
- **Cascade hardening**: custom properties inherit; var resolution runs after
  winners are applied; media filtering happens per-rule.

## Consequences

- Real-world CSS (variables, flex rows/columns, responsive breakpoints,
  structural pseudo-classes) now works and is tested. 101 workspace tests pass.
- Flex is single-line and content-sized; no flex-grow/shrink, wrapping, or
  justify/align distribution yet. `:hover` and dynamic states are gaps.
- Cascade evaluates media per viewport; resizing recomputes (already wired).

## Verification

- `cargo test --workspace` -> 101 tests (css m5: variables/flex/media/pseudo;
  layout display:none).
- Engine + app build; new `fixtures/m5-css.html` demonstrates the features.