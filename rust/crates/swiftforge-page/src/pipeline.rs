//! End-to-end rendering pipeline for M1.

use swiftforge_css::parse_stylesheet;
use swiftforge_display::build_display_list;
use swiftforge_dom::Document;
use swiftforge_html::parse;
use swiftforge_render::{render, Canvas};

/// Viewport dimensions in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

/// The full output of rendering a document.
pub struct RenderOutput {
    pub document: Document,
    pub canvas: Canvas,
    pub display_items: usize,
    pub node_count: usize,
}

/// Load an HTML string (with optional inline CSS) and render it at the given
/// viewport. This is the one code path for all rendering.
/// Static render, used by hosts and tests: no document policy, so author
/// inline styles apply.
pub fn load_html(html: &str, inline_css: &str, viewport: Viewport) -> RenderOutput {
    swiftforge_css::set_inline_styles(true);
    tracing::info!(viewport = ?viewport, "pipeline: parse");
    let document = parse(html);

    tracing::info!("pipeline: css");
    // Combine author CSS from <style> elements with any extra inline CSS.
    let mut css = inline_css.to_string();
    for id in document.descendants(document.root()) {
        if document.node(id).tag() == Some("style") {
            css.push_str(&document.text_content(id));
            css.push('\n');
        }
    }
    let sheet = parse_stylesheet(&css);
    let styles = swiftforge_css::cascade_with_media(
        &document,
        &sheet,
        &swiftforge_css::MediaContext::screen(viewport.width, viewport.height),
    );

    tracing::info!("pipeline: layout");
    let root = swiftforge_layout::layout_document_in_viewport(
        &document,
        &styles,
        viewport.width,
        viewport.height,
    );

    tracing::info!("pipeline: display list");
    let list = build_display_list(&root);
    let display_items = list.items.len();

    tracing::info!("pipeline: raster");
    let canvas = render(&list, viewport.width as usize, viewport.height as usize);

    RenderOutput {
        node_count: document.node_count(),
        document,
        canvas,
        display_items,
    }
}