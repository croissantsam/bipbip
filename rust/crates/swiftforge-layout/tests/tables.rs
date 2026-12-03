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
