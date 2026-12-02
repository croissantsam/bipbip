# CSS support matrix (M1)

"Supported" means there is a test in `swiftforge-css/tests/css.rs`. Unsupported
properties are ignored, never faked.

## Selectors

| Selector | Status |
|---|---|
| Type (`p`) | ✅ |
| Class (`.x`) | ✅ |
| ID (`#a`) | ✅ |
| Universal (`*`) | ✅ |
| Pseudo-class `:root` / `:first-child` / `:last-child` | ✅ | others don't match |
| Descendant (`.a .b`) | ✅ |
| Child (`>`), sibling (`+`/`~`) | ❌ |
| Attribute selectors | ❌ |
| Pseudo-classes/elements | ❌ |

## Properties

| Property | Status | Notes |
|---|---|---|
| `display` (block/inline) | ✅ | Others ignored |
| `color` | ✅ | hex, named subset |
| `background-color` | ✅ | hex, named subset |
| `background` shorthand | ❌ | `background: #ff0000` paints nothing today; use `background-color` |
| `font-size` | ✅ | px, em, rem, % |
| `width` / `height` | ✅ | px, em, rem, % |
| `margin`, `padding` (+ per-side) | ✅ | content-box model |
| `border` | ⚠️ | Width parsed; color/style not painted yet |
| `text-align` | ❌ | Inherited but unused |
| Custom properties (`--x`) + `var()` | ✅ | with fallback, inheritance |
| `@media (min/max-width)` | ✅ | px, evaluated vs viewport |
| `display: flex` / `inline-flex` | ✅ | row/column, single line |
| `flex-direction` | ✅ | row/column |
| `display: none` | ✅ | zero-size box |

## Cascade

- Specificity (id, class, type) + source order. ✅
- Inheritance for color/font-size/font-family/font-weight/text-align. ✅
- Shorthand `margin`/`padding` (1–4 values partially; uniform + per-side). ⚠️

## Not supported

Grid, transforms, animations, transitions, `:hover`/dynamic pseudo-classes,
child/sibling combinators, attribute selectors. Flex is single-line only
(no wrap, grow/shrink, or alignment distribution yet).