//! Table layout: rows of cells, column widths taken from what the cells hold.
//!
//! A deliberate slice of the CSS table model: a `display: table` box gets
//! `display: table-row` children (through header/footer groups) whose
//! `display: table-cell` children are placed side by side — each column as wide
//! as its widest cell, each row as tall as its tallest. `colspan`/`rowspan`,
//! `border-collapse` and caption placement are not implemented yet.

use super::*;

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

        // Column widths: the widest cell in each column, with an explicit width
        // acting as a floor. The table shrinks to fit its content when it has no
        // declared width, and is scaled to the space it was given when it does.
        let columns = rows
            .iter()
            .map(|(_, cells)| cells.len())
            .max()
            .unwrap_or(0);
        let mut wanted = vec![0.0f32; columns];
        let mut narrowest = vec![0.0f32; columns];
        for (_, cells) in &rows {
            for (col, &cell) in cells.iter().enumerate() {
                let (cell_min, cell_pref, edges) = self.cell_width(cell, font_size, width);
                narrowest[col] = narrowest[col].max(cell_min + edges);
                wanted[col] = wanted[col].max(cell_pref + edges);
            }
        }
        let total: f32 = wanted.iter().sum();
        let table_width = if style.get("width").is_some() {
            width
        } else {
            width.min(total)
        };
        let widths = fit_columns(&wanted, &narrowest, table_width);

        let row_template = table.clone();
        let mut y = 0.0;
        for (row_id, cells) in &rows {
            let mut laid = Vec::with_capacity(cells.len());
            for (col, &cell_id) in cells.iter().enumerate() {
                let column = widths.get(col).copied().unwrap_or(0.0);
                // A cell is handed its column's outer width; its own padding and
                // border come out of that.
                let mut cell = self.build_box(cell_id, column, 0.0, pct_basis);
                cell.rect.width = column.max(cell.rect.width);
                laid.push(cell);
            }
            // A row is as tall as its tallest cell, and every cell stretches to
            // the row: that is what makes a table look like a table.
            let row_height = laid.iter().fold(0.0f32, |height, cell| {
                height.max(
                    cell.margin.vertical()
                        + cell.border.vertical()
                        + cell.padding.vertical()
                        + cell.rect.height,
                )
            });
            for cell in &mut laid {
                let inner = row_height
                    - cell.margin.vertical()
                    - cell.border.vertical()
                    - cell.padding.vertical();
                cell.rect.height = inner.max(cell.rect.height);
            }

            let mut row = row_template.clone();
            row.kind = BoxKind::TableRow;
            row.node = *row_id;
            row.rect = crate::geometry::Rect::new(0.0, 0.0, table_width, row_height);
            row.margin = Spacing::all(0.0);
            row.padding = Spacing::all(0.0);
            row.border = Spacing::all(0.0);
            row.background = None;
            row.background_gradients.clear();
            row.border_color = None;
            row.border_radius = 0.0;
            row.text.clear();
            row.lines.clear();
            row.runs.clear();
            row.children = laid;
            table.children.push(row);
            y += row_height;
        }

        table.rect.width = table_width;
        table.rect.height = y;
        table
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

    /// The narrowest and preferred outer widths of a cell (content plus its own
    /// padding and border), and those edges.
    fn cell_width(&self, id: NodeId, font_size: f32, avail: f32) -> (f32, f32, f32) {
        let style = self.style(id).cloned().unwrap_or_default();
        let cell_size = style
            .get("font-size")
            .map(|v| v.to_px(font_size, avail))
            .unwrap_or(font_size);
        let padding = self.spacing(&style, "padding", avail);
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
            return (width, width, edges);
        }
        let inherited = TextRunSpec {
            start: 0,
            end: 0,
            font: resolve_font(&style),
            color: (0, 0, 0),
            font_size: cell_size,
        };
        let mut text = String::new();
        let mut runs = Vec::new();
        for &child in self.doc.node(id).children() {
            self.collect_inline(child, &mut text, &mut runs, &inherited);
        }
        if runs.is_empty() {
            return (0.0, 0.0, edges);
        }
        let preferred = self.measure_between(&text, 0, text.len(), &runs);
        let narrowest = split_keep_space(&text).iter().fold(0.0f32, |widest, (word, start)| {
            widest.max(self.measure_between(&text, *start, start + word.len(), &runs))
        });
        (narrowest, preferred, edges)
    }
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
