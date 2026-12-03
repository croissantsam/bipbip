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
(document order, with header/footer groups traversed transparently) and places
their cells on a grid: each cell takes the first free slot of its row and marks
the slots its `colspan`/`rowspan` covers (`rowspan="0"`, and any span running
past the last row, stops at the end of the table). Then:

1. weights each column by its widest single-column cell — a cell's preferred
   width is the width of its text on one line, its narrowest is its widest word,
   and an explicit `width` (property or the legacy attribute) fixes the column.
   A spanning cell that wants more than its columns give gets the shortfall
   shared equally between them;
2. sizes the table to its content, capped by the space it was given, unless it
   declares a width of its own — then that width is used even past the
   container, so a wide table overflows instead of being squeezed;
3. scales columns proportionally to that width, but never below the narrowest
   each column can be;
4. builds each cell at the width of the columns it covers, makes each row as
   tall as its tallest single-row cell (a row-spanning cell that needs more
   spreads the shortfall over its rows), and stretches every cell over its
   span.

**Borders can be collapsed.** With `border-collapse: collapse` on the table, the
two cells sharing an edge each paint half of the wider of their two borders, so
the line between them is drawn once instead of twice. The table's own outer edge
is left alone (a cell's boundary border keeps its full width). Cells are built at
the width their columns leave, so their own padding and border come out of the
column instead of pushing them past it.

**Positioning is a second pass.** The builder already knows column widths and
row heights, so it places rows and cells relative to the table's content origin
and `position_table` only adds that origin and lays out what each cell holds: a
cell holds normal block content (paragraphs, lists, nested flex, a nested table)
at absolute coordinates like any other box. Rows themselves paint nothing — they
are a `BoxKind::TableRow` with no background, border or text.

## Consequences

- Tests: `swiftforge-layout/tests/tables.rs` (11 — cells side by side and
  adjacent, the widest cell sets the column, an explicit width fixes one, a wide
  table overflows, a row is as tall as its tallest cell and the short one
  stretches, header and body rows are rows, a table shrinks to its content, a
  `colspan` cell covers its columns, a `rowspan` cell covers its rows while the
  row below sits beside it, `rowspan="0"` runs to the end of the table, and a
  span wider than the grid still lays out) and `swiftforge-page/tests/tables.rs`
  (3 — two cell backgrounds paint left of one another in the window's pixels,
  the cells' text shares a baseline with the second to the right of the first,
  and a `colspan` cell's background covers both columns), plus a cell's padding
  and border fitting inside its column and a collapsed border painting one line
  rather than two.
- Because rows are laid out in two dimensions, a table can no longer be
  "accidentally readable" as a list when its layout is wrong: a regression shows
  up in the geometry, and in the pixels.

## Limits

- **`border-collapse` is a shared-line approximation.** Each side of a shared
  edge takes half of the wider border, but styles and colours do not compete as
  the spec says: a cell with no border on a collapsed table has a gap, and the
  table's own border and the cells' outer borders are not merged, so an outer
  edge can still show the table's border behind the cells'.
- **Spans are not width-negotiated like the spec's.** A spanning cell's width is
  the sum of its columns and its height the sum of its rows; it influences them
  through the shared shortfall, not through per-cell redistribution after the
  table's width is known. A `colspan` larger than the grid grows the grid rather
  than being clamped to the column count.
- **No anonymous table boxes.** Text or blocks sitting directly in a `<table>`
  (outside a row and cell) are ignored, and a `<tr>` outside a table lays out as
  a plain block.
- **No caption.** `caption` is collected as a `table-caption` box but the table
  builder does not place it; it is skipped.
- Percentage widths inside a cell resolve against the cell's width, and the
  table does not shrink-wrap around floats or images it does not measure.
- This is a *layout* slice: `table-layout: fixed`, `empty-cells`,
  `caption-side` and `border-spacing` are not implemented.
