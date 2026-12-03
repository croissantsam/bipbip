#![cfg(target_os = "macos")]
//! Tables: cells sit side by side, a column is as wide as its widest cell, a row
//! as tall as its tallest, and the table fits its content (or the width it was
//! given) rather than stacking everything vertically.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str, viewport: f32) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, viewport)
}

fn table_of(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Table {
        return Some(b);
    }
    b.children.iter().find_map(table_of)
}

fn the_table(root: &LayoutBox) -> &LayoutBox {
    table_of(root).expect("a table box")
}

fn cells(table: &LayoutBox) -> Vec<&LayoutBox> {
    table
        .children
        .iter()
        .flat_map(|row| {
            assert_eq!(row.kind, BoxKind::TableRow, "a table's child is a row");
            row.children.iter()
        })
        .collect()
}

#[test]
fn cells_sit_side_by_side() {
    let root = layout(
        "<table><tr><td>one</td><td>two</td><td>three</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let cells = cells(table);
    assert_eq!(cells.len(), 3, "three cells");
    let y = cells[0].rect.y;
    for cell in &cells {
        assert_eq!(cell.rect.y, y, "cells of a row share a top edge");
        assert!(cell.rect.width > 0.0, "a cell has width");
    }
    assert!(
        cells[1].rect.x > cells[0].rect.x && cells[2].rect.x > cells[1].rect.x,
        "cells advance to the right: {:?}",
        cells.iter().map(|c| c.rect.x).collect::<Vec<_>>()
    );
    // And they are adjacent, not spread apart.
    let first_right = cells[0].rect.x + cells[0].rect.width;
    assert!(
        (cells[1].rect.x - first_right).abs() < 0.5,
        "the second cell starts where the first ends: {} vs {first_right}",
        cells[1].rect.x
    );
}

#[test]
fn the_widest_cell_sets_the_column() {
    let root = layout(
        "<table><tr><td>a much longer cell</td><td>x</td></tr></table>",
        400.0,
    );
    let cells = cells(the_table(&root));
    assert!(
        cells[0].rect.width > cells[1].rect.width * 2.0,
        "the wide cell must get the wide column: {} vs {}",
        cells[0].rect.width,
        cells[1].rect.width
    );
}

#[test]
fn an_explicit_width_fixes_a_column() {
    let root = layout(
        "<table><tr><td style='width: 200px'>a</td><td>b</td></tr></table>",
        400.0,
    );
    let cells = cells(the_table(&root));
    assert!(
        (cells[0].rect.width - 200.0).abs() < 0.5,
        "the declared width is honoured: {}",
        cells[0].rect.width
    );
}

#[test]
fn a_wide_table_overflows_instead_of_shrinking() {
    let root = layout("<table style='width: 500px'><tr><td>a</td></tr></table>", 300.0);
    let table = the_table(&root);
    assert!(
        (table.rect.width - 500.0).abs() < 0.5,
        "a declared width is not clamped to the container: {}",
        table.rect.width
    );
}

/// The deepest number of laid-out lines in a box.
fn lines(b: &LayoutBox) -> usize {
    b.children.iter().map(lines).max().unwrap_or(0).max(b.lines.len())
}

#[test]
fn a_row_is_as_tall_as_its_tallest_cell() {
    let root = layout(
        "<table style='width: 120px'><tr><td>a</td><td>many words here to wrap around</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let row = &table.children[0];
    let cells = cells(table);
    assert!(
        lines(cells[1]) >= 2,
        "the long cell must wrap: {} lines",
        lines(cells[1])
    );
    assert!(
        row.rect.height > 19.2,
        "the row grows to hold the wrapped cell: {}",
        row.rect.height
    );
    assert!(
        (cells[0].rect.height - cells[1].rect.height).abs() < 0.01,
        "the short cell stretches to the same height: {} vs {}",
        cells[0].rect.height,
        cells[1].rect.height
    );
}

#[test]
fn header_and_body_rows_are_rows_of_the_table() {
    let root = layout(
        "<table><thead><tr><th>h1</th><th>h2</th></tr></thead>\
         <tbody><tr><td>a</td><td>b</td></tr></tbody></table>",
        400.0,
    );
    let table = the_table(&root);
    assert_eq!(table.children.len(), 2, "one row per <tr>, through the groups");
    let rows = &table.children;
    assert!(
        rows[1].rect.y >= rows[0].rect.y + rows[0].rect.height - 0.01,
        "the body row starts below the header row: {} vs {}+{}",
        rows[1].rect.y,
        rows[0].rect.y,
        rows[0].rect.height
    );
    assert_eq!(cells(table).len(), 4);
}

#[test]
fn a_colspan_cell_covers_its_columns() {
    let root = layout(
        "<table style='width: 300px'><tr><td colspan='2'>wide</td></tr>\
         <tr><td>a</td><td>b</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let cells = cells(table);
    assert_eq!(cells.len(), 3, "two cells on the second row, one above them");
    let both = cells[1].rect.width + cells[2].rect.width;
    assert!(
        (cells[0].rect.width - both).abs() < 0.5,
        "the spanning cell is as wide as the two columns: {} vs {both}",
        cells[0].rect.width
    );
    assert!(
        cells[2].rect.x > cells[1].rect.x,
        "the columns below it are still two: {} vs {}",
        cells[2].rect.x,
        cells[1].rect.x
    );
    assert!(
        cells[1].rect.y > cells[0].rect.y + cells[0].rect.height - 0.5,
        "the second row starts below the spanning cell"
    );
}

#[test]
fn a_rowspan_cell_covers_its_rows() {
    let root = layout(
        "<table><tr><td rowspan='2'>tall</td><td>a</td></tr>\
         <tr><td>b</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let cells = cells(table);
    assert_eq!(cells.len(), 3, "the spanning cell belongs to the first row only");
    let (tall, _first, second) = (cells[0], cells[1], cells[2]);
    let rows = &table.children;
    let both = rows[0].rect.height + rows[1].rect.height;
    assert!(
        (tall.rect.height - both).abs() < 0.5,
        "the row-spanning cell is as tall as both rows: {} vs {both}",
        tall.rect.height
    );
    assert!(
        second.rect.x >= tall.rect.x + tall.rect.width - 0.5,
        "the cell below it sits beside, not under: {} vs {}",
        second.rect.x,
        tall.rect.x + tall.rect.width
    );
    assert!(
        second.rect.y >= tall.rect.y + rows[0].rect.height - 0.5,
        "and on the second row: {} vs {}",
        second.rect.y,
        tall.rect.y + rows[0].rect.height
    );
}

#[test]
fn rowspan_zero_runs_to_the_end_of_the_table() {
    let root = layout(
        "<table><tr><td rowspan='0'>all</td><td>a</td></tr>\
         <tr><td>b</td></tr><tr><td>c</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let cells = cells(table);
    assert_eq!(cells.len(), 4);
    assert!(
        (cells[0].rect.height - table.rect.height).abs() < 0.5,
        "the cell runs the table's height: {} vs {}",
        cells[0].rect.height,
        table.rect.height
    );
}

#[test]
fn a_span_wider_than_the_grid_still_lays_out() {
    let root = layout(
        "<table><tr><td colspan='4' rowspan='3'>huge</td></tr><tr><td>a</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let cells = cells(table);
    assert_eq!(cells.len(), 2);
    assert!(
        cells[0].rect.width > cells[1].rect.width,
        "the span widens the grid: {} vs {}",
        cells[0].rect.width,
        cells[1].rect.width
    );
    assert!(
        cells[1].rect.x > cells[0].rect.x,
        "the second row's cell skips the slots the span took: {} vs {}",
        cells[1].rect.x,
        cells[0].rect.x
    );
}

#[test]
fn a_padded_cell_stays_inside_its_column() {
    let root = layout(
        "<table style='width: 200px'><tr>\
         <td style='padding: 10px; border: 2px solid #000'>a</td>\
         <td style='padding: 10px; border: 2px solid #000'>b</td></tr></table>",
        400.0,
    );
    let table = the_table(&root);
    let cells = cells(table);
    let outer: f32 = cells
        .iter()
        .map(|cell| cell.rect.width + cell.padding.horizontal() + cell.border.horizontal())
        .sum();
    assert!(
        (outer - table.rect.width).abs() < 0.5,
        "the cells' padding and border fit in the table, they do not add to it: {outer} vs {}",
        table.rect.width
    );
    let first_right = cells[0].rect.x + cells[0].rect.width + cells[0].padding.right + cells[0].border.right;
    let second_left = cells[1].rect.x - cells[1].padding.left - cells[1].border.left;
    assert!(
        (first_right - second_left).abs() < 0.5,
        "the cells' border boxes are adjacent: {first_right} vs {second_left}"
    );
}

#[test]
fn a_collapsed_border_is_painted_once() {
    let collapsed = layout(
        "<table style='border-collapse: collapse'><tr>\
         <td style='border: 4px solid #000'>a</td>\
         <td style='border: 4px solid #000'>b</td></tr></table>",
        400.0,
    );
    let shared = cells(the_table(&collapsed));
    assert!(
        (shared[0].border.right - 2.0).abs() < 0.01 && (shared[1].border.left - 2.0).abs() < 0.01,
        "each side of the shared line takes half of it: {} and {}",
        shared[0].border.right,
        shared[1].border.left
    );
    assert!(
        (shared[0].border.left - 4.0).abs() < 0.01,
        "the table's own edge is not halved: {}",
        shared[0].border.left
    );

    let separate = layout(
        "<table><tr><td style='border: 4px solid #000'>a</td>\
         <td style='border: 4px solid #000'>b</td></tr></table>",
        400.0,
    );
    let apart = cells(the_table(&separate));
    assert!(
        (apart[0].border.right - 4.0).abs() < 0.01 && (apart[1].border.left - 4.0).abs() < 0.01,
        "separate borders are not halved: {} and {}",
        apart[0].border.right,
        apart[1].border.left
    );
}

#[test]
fn the_thicker_border_wins_the_shared_line() {
    let root = layout(
        "<table style='border-collapse: collapse'><tr>\
         <td style='border: 6px solid #000'>a</td>\
         <td style='border: 2px solid #000'>b</td></tr></table>",
        400.0,
    );
    let cells = cells(the_table(&root));
    assert!(
        (cells[0].border.right - 3.0).abs() < 0.01 && (cells[1].border.left - 3.0).abs() < 0.01,
        "both sides of the line take half of the thicker border: {} and {}",
        cells[0].border.right,
        cells[1].border.left
    );
}

#[test]
fn a_table_shrinks_to_its_content() {
    let root = layout("<table><tr><td>short</td></tr></table>", 800.0);
    let table = the_table(&root);
    let wide = layout("<table><tr><td>a considerably longer line of text</td></tr></table>", 800.0);
    let wide_table = the_table(&wide);
    assert!(
        wide_table.rect.width > table.rect.width,
        "the table is as wide as its content, not the page: {} vs {}",
        wide_table.rect.width,
        table.rect.width
    );
}
