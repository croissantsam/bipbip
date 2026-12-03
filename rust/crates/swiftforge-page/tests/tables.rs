#![cfg(target_os = "macos")]
//! A table's cells are painted side by side in the window, not stacked.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.render();
    page
}

/// Min and max x of pixels closest to `rgb`.
fn span(page: &InteractivePage, rgb: [u8; 3]) -> Option<(usize, usize, usize)> {
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let mut min_x = usize::MAX;
    let mut max_x = 0;
    let mut count = 0;
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let x = i % width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            count += 1;
        }
    }
    (count > 0).then_some((min_x, max_x, count))
}

#[test]
fn cell_backgrounds_paint_side_by_side() {
    let page = page(
        "<table style='margin: 0'><tr>\
         <td style='background: #ff0000; width: 100px; height: 80px'>A</td>\
         <td style='background: #00ff00; width: 100px; height: 80px'>B</td>\
         </tr></table>",
    );
    let red = span(&page, [255, 0, 0]).expect("the first cell's background");
    let green = span(&page, [0, 255, 0]).expect("the second cell's background");
    assert!(red.2 > 1000, "the red cell must be filled: {} px", red.2);
    assert!(green.2 > 1000, "the green cell must be filled: {} px", green.2);
    assert!(
        red.1 < green.0,
        "the red cell is left of the green one: red ends at {}, green starts at {}",
        red.1,
        green.0
    );
}

#[test]
fn a_colspan_cell_paints_across_its_columns() {
    let page = page(
        "<table style='margin: 0'>\
         <tr><td colspan='2' style='background: #ff0000; height: 40px'>top</td></tr>\
         <tr><td style='background: #00ff00; height: 40px'>left</td>\
         <td style='background: #0000ff; height: 40px'>right</td></tr>\
         </table>",
    );
    let red = span(&page, [255, 0, 0]).expect("the spanning cell's background");
    let green = span(&page, [0, 255, 0]).expect("the left cell's background");
    let blue = span(&page, [0, 0, 255]).expect("the right cell's background");
    assert!(
        red.0 <= green.0 && red.1 >= blue.1,
        "the spanning cell covers both columns: red {}..{}, green {}..{}, blue {}..{}",
        red.0,
        red.1,
        green.0,
        green.1,
        blue.0,
        blue.1
    );
    assert!(
        blue.0 > green.1,
        "the two cells below are still side by side: green ends at {}, blue starts at {}",
        green.1,
        blue.0
    );
}

/// The width, in pixels, of the second run of border-coloured pixels along a
/// horizontal line: the shared edge between two cells.
fn shared_line(html: &str) -> usize {
    let page = page(html);
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let y = 30; // between the cells' top border and their bottom border
    let row = &canvas.pixels[y * width * 4..(y + 1) * width * 4];
    let mut runs = Vec::new();
    let mut run = 0;
    for px in row.chunks_exact(4) {
        if px[0] < 40 && px[1] < 40 && px[2] < 40 {
            run += 1;
        } else if run > 0 {
            runs.push(run);
            run = 0;
        }
    }
    if run > 0 {
        runs.push(run);
    }
    assert!(
        runs.len() == 3,
        "two cell edges and the line between them, got {runs:?}"
    );
    runs[1]
}

#[test]
fn a_collapsed_border_paints_one_line() {
    let cells = |table_style: &str| {
        format!(
            "<table style='margin: 0; {table_style}'><tr>\
             <td style='border: 4px solid #000; height: 60px; padding-left: 20px; padding-right: 20px'></td>\
             <td style='border: 4px solid #000; height: 60px; padding-left: 20px; padding-right: 20px'></td>\
             </tr></table>"
        )
    };
    let separate = shared_line(&cells(""));
    let collapsed = shared_line(&cells("border-collapse: collapse"));
    assert_eq!(separate, 8, "two 4px borders are painted side by side");
    assert_eq!(collapsed, 4, "one 4px line, painted once");
}

#[test]
fn cell_text_is_on_one_line() {
    let page = page(
        "<table style='margin: 0'><tr><td>left</td><td>right</td></tr></table>",
    );
    let runs = page.text_runs();
    let left = runs
        .iter()
        .find(|run| run.text.contains("left"))
        .expect("the first cell's text");
    let right = runs
        .iter()
        .find(|run| run.text.contains("right"))
        .expect("the second cell's text");
    assert!(
        (left.baseline_y - right.baseline_y).abs() < 0.5,
        "both cells share a baseline: {} vs {}",
        left.baseline_y,
        right.baseline_y
    );
    assert!(
        right.x > left.x,
        "the second cell's text starts to the right: {} vs {}",
        right.x,
        left.x
    );
}
