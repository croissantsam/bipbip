# 0013 — Tables lay out rows and cells, not stacked blocks

Status: accepted (2026-12-03).

## Context

`<table>` was mapped to `display: block` in the user-agent defaults, and nothing
in `swiftforge-layout` knew about `table-row` or `table-cell`. A table therefore
became a pile of blocks: every `<tr>` and `<td>` on its own line, one column
wide. Documentation pages, pricing pages, comparison tables and dashboards — the
places tables are actually used — were unreadable.

The engine has no anonymous-table-box machinery, and a full CSS table
implementation (column groups, `colspan`/`rowspan`, `border-collapse`, caption
placement, percentage widths resolved against the table) is a project of its own.
Skipping tables entirely was the worse option: tables are common enough that a
missing layout shows up on the first real page.

## Decision

**The UA defaults name the table parts.** `table` → `table`, `tr` → `table-row`,
`td`/`th` → `table-cell`, `thead`/`tbody`/`tfoot` → `table-row-group`,
`caption` → `table-caption`, `colgroup`/`col` → `none` (nothing paints for them
in this model).

**Layout has a table box of its own.** `build_table` collects the table's rows
(document order, with header/footer groups traversed transparently), then:

1. weights each column by its widest cell — a cell's preferred width is the
   width of its text on one line, its narrowest is its widest word, and an
   explicit `width` (property or the legacy attribute) fixes the column;
2. sizes the table to its content, capped by the space it was given, unless it
   declares a width of its own — then that width is used even past the
   container, so a wide table overflows instead of being squeezed;
3. scales columns proportionally to that width, but never below the narrowest
   each column can be;
4. builds each cell with its column's width, makes the row as tall as its
   tallest cell, and stretches every cell to the row.

**Positioning is a second pass.** `position_table` places cells left to right
along their row and rows top to bottom, then positions each cell's children, so
a cell holds normal block content (paragraphs, lists, nested flex) at absolute
coordinates like any other box. Rows themselves paint nothing — they are a
`BoxKind::TableRow` with no background, border or text.

## Consequences

- Tests: `swiftforge-layout/tests/tables.rs` (7 — cells side by side and
  adjacent, the widest cell sets the column, an explicit width fixes one, a wide
  table overflows, a row is as tall as its tallest cell and the short one
  stretches, header and body rows are rows, a table shrinks to its content) and
  `swiftforge-page/tests/tables.rs` (2 — two cell backgrounds paint left of one
  another in the window's pixels, and the cells' text shares a baseline with the
  second to the right of the first).
- Because rows are laid out in two dimensions, a table can no longer be
  "accidentally readable" as a list when its layout is wrong: a regression shows
  up in the geometry, and in the pixels.

## Limits

- **No `colspan`/`rowspan`.** A spanning cell occupies one column; its text will
  be cramped into that column's width.
- **No `border-collapse`.** Every cell paints its own border, so two adjacent
  bordered cells show a double line and there is no shared grid.
- **No anonymous table boxes.** Text or blocks sitting directly in a `<table>`
  (outside a row and cell) are ignored, and a `<tr>` outside a table lays out as
  a plain block.
- **No caption.** `caption` is collected as a `table-caption` box but the table
  builder does not place it; it is skipped.
- Percentage widths inside a cell resolve against the cell's width, and the
  table does not shrink-wrap around floats or images it does not measure.
- This is a *layout* slice: `table-layout: fixed`, `empty-cells`,
  `caption-side` and `border-spacing` are not implemented.
