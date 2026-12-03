#![cfg(target_os = "macos")]
//! `align-content: center` on a wrapping flex container in the window: the lines
//! sit in the middle of the container's background.

use swiftforge_page::{InteractivePage, Viewport};

fn page(align: &str) -> InteractivePage {
    let html = format!(
        "<div style='display: flex; flex-wrap: wrap; align-content: {align}; \
         height: 200px; width: 200px; background: #ff0000'>\
         <div style='width: 60px; height: 40px; background: #00ff00'></div>\
         <div style='width: 60px; height: 40px; background: #00ff00'></div>\
         <div style='width: 60px; height: 40px; background: #00ff00'></div>\
         <div style='width: 60px; height: 40px; background: #00ff00'></div>\
         </div>"
    );
    let mut page = InteractivePage::new(
        &html,
        Viewport {
            width: 300.0,
            height: 300.0,
        },
    );
    page.render();
    page
}

fn rows(page: &InteractivePage, rgb: [u8; 3]) -> Vec<usize> {
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let mut rows: Vec<usize> = Vec::new();
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let y = i / width;
            if rows.last() != Some(&y) {
                rows.push(y);
            }
        }
    }
    rows
}

#[test]
fn centred_lines_are_painted_in_the_middle_of_the_container() {
    let page = page("center");
    let red = rows(&page, [255, 0, 0]);
    let green = rows(&page, [0, 255, 0]);
    let container_top = *red.first().expect("the container's background") as f32;
    assert!(
        (red.len() as f32 - 200.0).abs() <= 1.0,
        "the container keeps its 200px height: {} rows",
        red.len()
    );
    assert!(
        !green.is_empty(),
        "the items paint their own background over it"
    );
    let first_line = *green.first().unwrap() as f32 - container_top;
    assert!(
        (first_line - 60.0).abs() <= 1.0,
        "the first line starts 60px down, the free space split above and below: {first_line}"
    );
    let last_line = *green.last().unwrap() as f32 - container_top;
    assert!(
        (last_line - 139.0).abs() <= 1.0,
        "and the second line ends 60px above the bottom: {last_line}"
    );
}

#[test]
fn lines_packed_at_the_top_leave_the_space_below() {
    let page = page("flex-start");
    let red = rows(&page, [255, 0, 0]);
    let green = rows(&page, [0, 255, 0]);
    let container_top = *red.first().expect("the container's background") as f32;
    let first_line = *green.first().unwrap() as f32 - container_top;
    assert!(
        first_line.abs() <= 1.0,
        "flex-start puts the first line at the top: {first_line}"
    );
    let last_line = *green.last().unwrap() as f32 - container_top;
    assert!(
        (last_line - 79.0).abs() <= 1.0,
        "and the two lines take the top 80px, leaving the rest: {last_line}"
    );
}
