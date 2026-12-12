//! Table layout: rows of cells on a grid, column widths taken from what the
//! cells hold, and cells that span columns or rows.
//!
//! A deliberate slice of the CSS table model: a `display: table` box gets
//! `display: table-row` children (through header/footer groups) whose
//! `display: table-cell` children are placed on a grid — each cell takes the
//! first free slot of its row and marks the slots its `colspan`/`rowspan`
//! covers — and the grid then gives columns their widths and rows their heights.
//! `border-collapse` and caption placement are not implemented yet.

use super::*;

/// A cell and the grid slots it occupies.
struct Placed {
    node: NodeId,
    col: usize,
    row: usize,
    colspan: usize,
    rowspan: usize,
    /// Preferred and narrowest outer widths (content plus its own padding and
    /// border).
    wanted: f32,
    narrowest: f32,
}

impl<'a> Builder<'a> {
    /// Lay out a `display: table` box in place of the normal block flow.
    pub(crate) fn build_table(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        width: f32,
        font_size: f32,
        base: &LayoutBox,
        pct_basis: f32,
    ) -> LayoutBox {
        let mut table = base.clone();
        table.kind = BoxKind::Table;
        table.children.clear();
        table.rect.height = 0.0;

        let rows = self.table_rows(id);
        if rows.is_empty() {
            return table;
        }

        let (placed, owners) = self.place_cells(&rows, font_size, width);
        let columns = placed
            .iter()
            .map(|cell| cell.col + cell.colspan)
            .max()
            .unwrap_or(0);

        // Column widths: the widest single-column cell in each column, plus any
        // extra a spanning cell needs spread over the columns it covers.
        let mut wanted = vec![0.0f32; columns];
        let mut narrowest = vec![0.0f32; columns];
        for cell in placed.iter().filter(|cell| cell.colspan == 1) {
            wanted[cell.col] = wanted[cell.col].max(cell.wanted);
            narrowest[cell.col] = narrowest[cell.col].max(cell.narrowest);
        }
        let mut spanning: Vec<&Placed> = placed.iter().filter(|cell| cell.colspan > 1).collect();
        spanning.sort_by_key(|cell| cell.colspan);
        for cell in spanning {
            spread(&mut wanted, cell.col, cell.colspan, cell.wanted);
            spread(&mut narrowest, cell.col, cell.colspan, cell.narrowest);
        }

        let total: f32 = wanted.iter().sum();
        // A table with no declared width shrinks to its content, up to the space
        // it was given; a declared width is honoured even past the container.
        let table_width = if style.get("width").is_some() {
            width
        } else {
            width.min(total)
        };
        let widths = fit_columns(&wanted, &narrowest, table_width);

        // Build every cell at the width of the columns it covers. `build_box`
        // takes that as the space available outside the cell's own padding and
        // border, so its content width already comes out right.
        let mut built: Vec<LayoutBox> = Vec::with_capacity(placed.len());
        for cell in &placed {
            let column: f32 = widths.iter().skip(cell.col).take(cell.colspan).sum();
            built.push(self.build_box(cell.node, column, 0.0, pct_basis, Measure::Line));
        }
        // Collapsed borders are shared: each side of a shared line gets half of
        // the wider of the two borders, so the line is painted once. This has to
        // happen before row heights, which count the borders.
        if matches!(
            style.get("border-collapse"),
            Some(swiftforge_css::Value::Ident(value)) if value == "collapse"
        ) {
            collapse_borders(&placed, &mut built, &owners);
        }

        // Row heights: the tallest single-row cell, plus any extra a row-spanning
        // cell needs spread over the rows it covers.
        let mut row_heights = vec![0.0f32; rows.len()];
        for (cell, laid) in placed.iter().zip(&built) {
            if cell.rowspan == 1 {
                row_heights[cell.row] = row_heights[cell.row].max(outer_height(laid));
            }
        }
        let mut spanning_rows: Vec<usize> = (0..placed.len())
            .filter(|&index| placed[index].rowspan > 1)
            .collect();
        spanning_rows.sort_by_key(|&index| placed[index].rowspan);
        for index in spanning_rows {
            let cell = &placed[index];
            let needed = outer_height(&built[index]);
            let have: f32 = row_heights
                .iter()
                .skip(cell.row)
                .take(cell.rowspan)
                .sum();
            let extra = needed - have;
            if extra > 0.0 {
                let span = cell.rowspan.min(row_heights.len() - cell.row).max(1);
                let share = extra / span as f32;
                for row in cell.row..cell.row + span {
                    row_heights[row] += share;
                }
            }
        }

        // Offsets, relative to the table's content origin; the second pass adds
        // the origin itself.
        let mut column_offsets = vec![0.0f32; columns + 1];
        let mut x = 0.0;
        for (index, column_width) in widths.iter().enumerate() {
            column_offsets[index] = x;
            x += column_width;
        }
        column_offsets[columns] = x;
        let mut row_offsets = vec![0.0f32; rows.len()];
        let mut y = 0.0;
        for (index, height) in row_heights.iter().enumerate() {
            row_offsets[index] = y;
            y += height;
        }

        // Row boxes first (they paint nothing), then cells into the row they
        // start on.
        let row_template = table.clone();
        let mut row_boxes: Vec<LayoutBox> = Vec::with_capacity(rows.len());
        for (index, (row_id, _)) in rows.iter().enumerate() {
            let mut row = row_template.clone();
            row.kind = BoxKind::TableRow;
            row.node = *row_id;
            row.rect = crate::geometry::Rect::new(
                0.0,
                row_offsets[index],
                table_width,
                row_heights[index],
            );
            row.margin = Spacing::all(0.0);
            row.padding = Spacing::all(0.0);
            row.border = Spacing::all(0.0);
            row.background = None;
            row.background_gradients.clear();
            row.border_colors = [None; 4];
            row.border_styles = [0; 4];
            row.outline_width = 0.0;
            row.outline_offset = 0.0;
            row.outline_color = None;
            row.border_radius = 0.0;
            row.text.clear();
            row.lines.clear();
            row.runs.clear();
            row_boxes.push(row);
        }
        for (cell, mut laid) in placed.iter().zip(built) {
            let span_height: f32 = row_heights
                .iter()
                .skip(cell.row)
                .take(cell.rowspan)
                .sum();
            laid.rect.x = column_offsets[cell.col]
                + laid.margin.left
                + laid.border.left
                + laid.padding.left;
            laid.rect.y = row_offsets[cell.row]
                + laid.margin.top
                + laid.border.top
                + laid.padding.top;
            let inner = span_height
                - laid.margin.vertical()
                - laid.border.vertical()
                - laid.padding.vertical();
            laid.rect.height = inner.max(laid.rect.height);
            // The content box is what the column leaves once the cell's own
            // padding and border are taken out.
            let span_width =
                column_offsets[(cell.col + cell.colspan).min(columns)] - column_offsets[cell.col];
            laid.rect.width =
                (span_width - laid.padding.horizontal() - laid.border.horizontal()).max(0.0);
            row_boxes[cell.row].children.push(laid);
        }

        table.children = row_boxes;
        table.rect.width = table_width.min(table.max_width).max(table.min_width);
        // `min-height`/`max-height` bound the table like any other box.
        table.rect.height = y.min(table.max_height).max(table.min_height);
        table
    }

    /// Place every cell on the grid: the first free slot of its row, extended by
    /// its `colspan` and `rowspan`.
    fn place_cells(
        &self,
        rows: &[(NodeId, Vec<NodeId>)],
        font_size: f32,
        avail: f32,
    ) -> (Vec<Placed>, Vec<Vec<Option<usize>>>) {
        let mut placed: Vec<Placed> = Vec::new();
        // Which placed cell owns each grid slot.
        let mut owners: Vec<Vec<Option<usize>>> = Vec::new();
        for (row, (_, cells)) in rows.iter().enumerate() {
            let mut col = 0usize;
            for &cell in cells {
                while is_taken(&owners, row, col) {
                    col += 1;
                }
                let attributes = self.doc.node(cell).attributes();
                let colspan = span_attribute(attributes.get("colspan")).unwrap_or(1).max(1);
                let left = rows.len() - row;
                // An absent `rowspan` is 1, an explicit `rowspan="0"` runs to the
                // end of the group, and either way a cell cannot run past the
                // table.
                let rowspan = match attributes.get("rowspan") {
                    None => 1,
                    Some(_) => match span_attribute(attributes.get("rowspan")) {
                        None | Some(0) => left,
                        Some(span) => span.clamp(1, left),
                    },
                };
                let index = placed.len();
                for dr in 0..rowspan {
                    for dc in 0..colspan {
                        own(&mut owners, row + dr, col + dc, index);
                    }
                }
                let (narrowest, wanted, edges) = self.cell_width(cell, font_size, avail);
                placed.push(Placed {
                    node: cell,
                    col,
                    row,
                    colspan,
                    rowspan,
                    wanted: wanted + edges,
                    narrowest: narrowest + edges,
                });
                col += colspan;
            }
        }
        (placed, owners)
    }

    /// The table's rows in document order, as (row node, its cells). Header and
    /// footer groups are transparent: their rows are the table's rows.
    fn table_rows(&self, id: NodeId) -> Vec<(NodeId, Vec<NodeId>)> {
        let mut rows = Vec::new();
        for &child in self.doc.node(id).children() {
            let Some(display) = self.style(child).map(|s| s.display().to_string()) else {
                continue;
            };
            match display.as_str() {
                "table-row" => {
                    let cells = self.row_cells(child);
                    if !cells.is_empty() {
                        rows.push((child, cells));
                    }
                }
                "table-row-group" | "table-header-group" | "table-footer-group" => {
                    for &row in self.doc.node(child).children() {
                        let is_row = self
                            .style(row)
                            .map(|s| s.display() == "table-row")
                            .unwrap_or(false);
                        if !is_row {
                            continue;
                        }
                        let cells = self.row_cells(row);
                        if !cells.is_empty() {
                            rows.push((row, cells));
                        }
                    }
                }
                _ => {}
            }
        }
        rows
    }

    fn row_cells(&self, row: NodeId) -> Vec<NodeId> {
        self.doc
            .node(row)
            .children()
            .iter()
            .copied()
            .filter(|&cell| {
                self.style(cell)
                    .map(|s| s.display() == "table-cell")
                    .unwrap_or(false)
                    && !self.is_hidden_style(cell)
            })
            .collect()
    }

    /// The narrowest and preferred content widths of a cell, and the width of its
    /// own padding and border.
    fn cell_width(&self, id: NodeId, font_size: f32, avail: f32) -> (f32, f32, f32) {
        let style = self.style(id).cloned().unwrap_or_default();
        let cell_size = style
            .get("font-size")
            .map(|v| v.to_px(font_size, avail))
            .unwrap_or(font_size);
        let padding = self.spacing(&style, "padding", font_size, avail);
        let border = resolve_border(&style, cell_size, avail, (0, 0, 0)).0;
        let edges = padding.horizontal() + border.horizontal();
        // An explicit width — the property or the old attribute — fixes the
        // column at that size.
        let declared = style
            .get("width")
            .map(|v| v.to_px(cell_size, avail))
            .filter(|w| *w > 0.0)
            .or_else(|| {
                self.doc
                    .node(id)
                    .attributes()
                    .get("width")
                    .and_then(|w| w.parse::<f32>().ok())
                    .filter(|w| *w > 0.0)
            });
        if let Some(width) = declared {
            // With `box-sizing: border-box` the authored width already includes the
            // cell's padding and border; otherwise it is the content width.
            let border_box = matches!(
                style.get("box-sizing"),
                Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s))
                    if s.trim() == "border-box"
            );
            let inner = if border_box {
                (width - edges).max(0.0)
            } else {
                width
            };
            return (inner, inner, edges);
        }
        let inherited = TextRunSpec {
            start: 0,
            end: 0,
            font: resolve_font(&style),
            color: (0, 0, 0),
            font_size: cell_size,
            letter_spacing: 0.0,
            word_spacing: 0.0,
        };
        let mut text = String::new();
        let mut runs = Vec::new();
        for &child in self.doc.node(id).children() {
            self.collect_inline(
                child,
                &mut text,
                &mut runs,
                &inherited,
                TextTransform::from_style(&style),
            );
        }
        if runs.is_empty() {
            return (0.0, 0.0, edges);
        }
        let preferred = self.measure_between(&text, 0, text.len(), &runs);
        let narrowest = split_keep_space(&text)
            .iter()
            .fold(0.0f32, |widest, (word, start)| {
                widest.max(self.measure_between(&text, *start, start + word.len(), &runs))
            });
        (narrowest, preferred, edges)
    }
}

/// A `colspan`/`rowspan` attribute: `None` when absent or unusable.
fn span_attribute(value: Option<&str>) -> Option<usize> {
    value.and_then(|text| text.trim().parse::<usize>().ok())
}

fn is_taken(owners: &[Vec<Option<usize>>], row: usize, col: usize) -> bool {
    owners
        .get(row)
        .and_then(|columns| columns.get(col))
        .map(|owner| owner.is_some())
        .unwrap_or(false)
}

fn own(owners: &mut Vec<Vec<Option<usize>>>, row: usize, col: usize, index: usize) {
    if owners.len() <= row {
        owners.resize(row + 1, Vec::new());
    }
    let columns = &mut owners[row];
    if columns.len() <= col {
        columns.resize(col + 1, None);
    }
    columns[col] = Some(index);
}

/// Share the border of every edge two cells have in common: each side takes half
/// of the wider of the two, so the line between them is painted once instead of
/// twice. Edges on the table's own boundary keep their full width.
fn collapse_borders(
    placed: &[Placed],
    built: &mut [LayoutBox],
    owners: &[Vec<Option<usize>>],
) {
    let borders: Vec<Spacing> = built.iter().map(|laid| laid.border).collect();
    let owner = |row: usize, col: usize| -> Option<usize> {
        owners
            .get(row)
            .and_then(|columns| columns.get(col))
            .copied()
            .flatten()
    };
    for (index, cell) in placed.iter().enumerate() {
        let mut border = borders[index];
        let mut left: Option<f32> = None;
        let mut right: Option<f32> = None;
        for row in cell.row..cell.row + cell.rowspan {
            if cell.col > 0 {
                if let Some(other) = owner(row, cell.col - 1) {
                    left = Some(left.unwrap_or(border.left).max(borders[other].right));
                }
            }
            if let Some(other) = owner(row, cell.col + cell.colspan) {
                right = Some(right.unwrap_or(border.right).max(borders[other].left));
            }
        }
        let mut top: Option<f32> = None;
        let mut bottom: Option<f32> = None;
        for col in cell.col..cell.col + cell.colspan {
            if cell.row > 0 {
                if let Some(other) = owner(cell.row - 1, col) {
                    top = Some(top.unwrap_or(border.top).max(borders[other].bottom));
                }
            }
            if let Some(other) = owner(cell.row + cell.rowspan, col) {
                bottom = Some(bottom.unwrap_or(border.bottom).max(borders[other].top));
            }
        }
        if let Some(width) = left {
            border.left = width / 2.0;
        }
        if let Some(width) = right {
            border.right = width / 2.0;
        }
        if let Some(width) = top {
            border.top = width / 2.0;
        }
        if let Some(width) = bottom {
            border.bottom = width / 2.0;
        }
        built[index].border = border;
    }
}

/// Give a spanning cell the width it wants: any shortfall over the columns it
/// covers is shared equally between them.
fn spread(columns: &mut [f32], start: usize, count: usize, want: f32) {
    let end = (start + count).min(columns.len());
    if start >= end {
        return;
    }
    let have: f32 = columns[start..end].iter().sum();
    let extra = want - have;
    if extra <= 0.0 {
        return;
    }
    let share = extra / (end - start) as f32;
    for column in &mut columns[start..end] {
        *column += share;
    }
}

/// A box's height including its own padding, border and margin.
fn outer_height(b: &LayoutBox) -> f32 {
    b.margin.vertical() + b.border.vertical() + b.padding.vertical() + b.rect.height
}

/// Scale columns to the table's width: proportionally, but never below the
/// narrowest each column can be. A table too narrow for even that overflows.
fn fit_columns(wanted: &[f32], narrowest: &[f32], total: f32) -> Vec<f32> {
    let sum: f32 = wanted.iter().sum();
    if sum <= 0.0 {
        return wanted.to_vec();
    }
    let scale = total / sum;
    wanted
        .iter()
        .zip(narrowest)
        .map(|(want, min)| (want * scale).max(*min).max(0.0))
        .collect()
}
