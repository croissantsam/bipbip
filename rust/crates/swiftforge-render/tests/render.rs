//! Render tests: display list construction and pixel output.

use swiftforge_display::build_display_list;
use swiftforge_render::render;

#[test]
fn empty_list_renders_white() {
    let list = swiftforge_display::DisplayList::default();
    let canvas = render(&list, 10, 10);
    assert_eq!(canvas.width, 10);
    assert!(canvas.pixels.chunks(4).all(|p| p[0] == 255 && p[3] == 255));
}

#[test]
fn fill_rect_paints_pixels() {
    use swiftforge_display::{DisplayItem, Paint, Rect};
    let list = swiftforge_display::DisplayList::from_items(vec![DisplayItem {
            node: 0,
            clip: None,
            paint: Paint::FillRect {
                rect: Rect {
                    x: 2.0,
                    y: 2.0,
                    width: 3.0,
                    height: 3.0,
                },
                color: (10, 20, 30),
                corners: Default::default(),
                blur: 0.0,
                opacity: 1.0,
            },
        }]);
    let canvas = render(&list, 10, 10);
    // Pixel at (3,3) should be the fill color.
    let idx = (3 * 10 + 3) * 4;
    assert_eq!(&canvas.pixels[idx..idx + 3], &[10, 20, 30]);
    // Pixel at (0,0) stays white.
    assert_eq!(&canvas.pixels[0..3], &[255, 255, 255]);
}

#[test]
fn text_run_marks_pixels() {
    use swiftforge_display::{DisplayItem, Paint};
    let list = swiftforge_display::DisplayList::from_items(vec![DisplayItem {
            node: 1,
            clip: None,
            paint: Paint::TextRun {
                x: 1.0,
                baseline_y: 12.0,
                font_size: 16.0,
                font: Default::default(),
                color: (0, 0, 0),
                text: "AB".to_string(),
                letter_spacing: 0.0,
                word_spacing: 0.0,
            },
        }]);
    let canvas = render(&list, 40, 20);
    let non_white = canvas.pixels.chunks(4).filter(|p| p[0] != 255).count();
    assert!(non_white > 0, "expected text pixels");
}

#[test]
fn display_list_from_layout_has_items() {
    use swiftforge_css::{cascade, parse_stylesheet};
    use swiftforge_html::parse;
    use swiftforge_layout::layout_document;

    let doc = parse("<div style='background-color:#ff0000'>hello</div>");
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    let list = build_display_list(&root);
    assert!(!list.items.is_empty());
}
#[test]
fn image_paint_renders() {
    use swiftforge_display::{DisplayItem, Paint, Rect};
    let mut pixels = vec![0u8; 4];
    pixels[0] = 200; pixels[1] = 10; pixels[2] = 10; pixels[3] = 255;
    let list = swiftforge_display::DisplayList::from_items(vec![DisplayItem {
            node: 0,
            clip: None,
            paint: Paint::Image {
                rect: Rect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 },
                pixels,
                img_width: 1,
                img_height: 1,
            },
        }]);
    let canvas = swiftforge_render::render(&list, 1, 1);
    assert_eq!(&canvas.pixels[0..4], &[200, 10, 10, 255]);
}

#[test]
fn border_rect_paints_a_ring() {
    use swiftforge_display::{DisplayItem, Paint, Rect};
    let list = swiftforge_display::DisplayList::from_items(vec![DisplayItem {
            node: 0,
            clip: None,
            paint: Paint::BorderRect {
                rect: Rect { x: 2.0, y: 2.0, width: 6.0, height: 6.0 },
                colors: [(255, 0, 0, 1.0); 4],
                corners: Default::default(),
                blur: 0.0,
                top: 2.0,
                right: 2.0,
                bottom: 2.0,
                left: 2.0,
                opacity: 1.0,
                styles: [0; 4],
            },
        }]);
    let canvas = render(&list, 10, 10);
    let px = |x: usize, y: usize| {
        let i = (y * 10 + x) * 4;
        [canvas.pixels[i], canvas.pixels[i + 1], canvas.pixels[i + 2]]
    };
    assert_eq!(px(2, 4), [255, 0, 0], "left edge painted");
    assert_eq!(px(4, 2), [255, 0, 0], "top edge painted");
    assert_eq!(px(5, 5), [255, 255, 255], "interior untouched");
    assert_eq!(px(0, 0), [255, 255, 255], "outside untouched");
}
