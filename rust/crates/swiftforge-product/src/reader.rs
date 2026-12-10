//! Reader mode: the article's text, without the menus and the footer around it.
//!
//! Chrome is found by element, not by guesswork about class names: `nav`,
//! `aside`, `header`, `footer`, `form`, `menu`, and the ARIA landmarks with the
//! same job are dropped, then the container that holds the most block text wins.
//! A page with no such container has no article, and the caller is told so
//! instead of being handed the whole page.

use swiftforge_dom::{Document, NodeId, NodeKind};

use swiftforge_page::InteractivePage;

/// The kind of an article block, so the reader view can style each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Heading(u8),
    Paragraph,
    Quote,
    Pre,
    ListItem,
}

/// One block of the article, with its text and no markup.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
}

/// The article a reader view shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Article {
    /// The document's title, or its first heading when it has no title.
    pub title: String,
    pub blocks: Vec<Block>,
    /// The element the article was taken from.
    pub source: NodeId,
}

/// The shortest text that counts as an article; anything less is a snippet, not
/// something to read.
const MIN_ARTICLE_CHARS: usize = 120;

/// The page's article, or `None` when the page is not an article.
pub fn extract(page: &InteractivePage) -> Option<Article> {
    let dom = page.dom();
    let doc = dom.borrow();
    extract_from(&doc)
}

/// The same extraction over a document the caller already holds.
pub fn extract_from(doc: &Document) -> Option<Article> {
    // Candidates are the containers an article lives in, innermost last, so a
    // tie goes to the tighter one: `<article>` over the `<body>` around it.
    let mut candidates: Vec<NodeId> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| {
            let node = doc.node(id);
            node.kind() == NodeKind::Element
                && matches!(
                    node.tag().unwrap_or_default(),
                    "article" | "main" | "section" | "div" | "body"
                )
        })
        .collect();
    candidates.reverse();

    let mut best: Option<(NodeId, usize)> = None;
    for id in candidates {
        if is_chrome(doc, id) {
            continue;
        }
        let score = block_text_len(doc, id);
        if best.map(|(_, best)| score > best).unwrap_or(true) {
            best = Some((id, score));
        }
    }
    let (source, score) = best?;
    if score < MIN_ARTICLE_CHARS {
        return None;
    }

    let mut blocks = Vec::new();
    collect_blocks(doc, source, &mut blocks);
    if blocks.is_empty() {
        return None;
    }
    let title = {
        let title = doc.title().trim().to_string();
        if title.is_empty() {
            blocks
                .iter()
                .find(|b| matches!(b.kind, BlockKind::Heading(_)))
                .map(|b| b.text.clone())
                .unwrap_or_default()
        } else {
            title
        }
    };
    Some(Article {
        title,
        blocks,
        source,
    })
}

/// Elements whose text is page chrome, not article: a menu, a sidebar, a form,
/// the footer, the cookie banner.
fn is_chrome(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    let tag = node.tag().unwrap_or_default();
    if matches!(
        tag,
        "nav" | "aside" | "header" | "footer" | "form" | "menu" | "button" | "select"
    ) {
        return true;
    }
    matches!(
        node.attributes().get("role").unwrap_or_default().trim(),
        "navigation" | "banner" | "contentinfo" | "search" | "menu" | "menubar"
    )
}

fn block_kind(tag: &str) -> Option<BlockKind> {
    Some(match tag {
        "h1" => BlockKind::Heading(1),
        "h2" => BlockKind::Heading(2),
        "h3" => BlockKind::Heading(3),
        "h4" => BlockKind::Heading(4),
        "h5" => BlockKind::Heading(5),
        "h6" => BlockKind::Heading(6),
        "p" => BlockKind::Paragraph,
        "blockquote" => BlockKind::Quote,
        "pre" => BlockKind::Pre,
        "li" => BlockKind::ListItem,
        _ => return None,
    })
}

/// Sum of the text of the blocks under `id`, skipping chrome.
fn block_text_len(doc: &Document, id: NodeId) -> usize {
    let mut total = 0;
    for &child in doc.node(id).children() {
        let node = doc.node(child);
        if node.kind() != NodeKind::Element || is_chrome(doc, child) {
            continue;
        }
        match block_kind(node.tag().unwrap_or_default()) {
            Some(_) => total += collapsed(&doc.text_content(child)).len(),
            None => total += block_text_len(doc, child),
        }
    }
    total
}

/// Blocks in tree order. A block does not descend into another block: a `<p>`
/// inside an `<li>` is the item's text, not a second block.
fn collect_blocks(doc: &Document, parent: NodeId, out: &mut Vec<Block>) {
    for &child in doc.node(parent).children() {
        let node = doc.node(child);
        if node.kind() != NodeKind::Element || is_chrome(doc, child) {
            continue;
        }
        match block_kind(node.tag().unwrap_or_default()) {
            Some(kind) => {
                let text = collapsed(&doc.text_content(child));
                if !text.is_empty() {
                    out.push(Block { kind, text });
                }
            }
            None => collect_blocks(doc, child, out),
        }
    }
}

fn collapsed(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
