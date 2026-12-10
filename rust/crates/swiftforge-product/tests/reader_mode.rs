//! Reader mode keeps the article and drops the page's chrome.

use swiftforge_product::reader::{extract, BlockKind};
use swiftforge_page::{InteractivePage, Viewport};

const PAGE: &str = "<html><head><title>Silent spring</title></head><body>\
     <nav><a href='/'>Home</a><a href='/sports'>Sports</a><a href='/biz'>Markets</a></nav>\
     <article>\
       <h1>Silent spring</h1>\
       <p>The river ran clear again in April, and the herons came back to the shallows \
          below the old mill, where nobody had seen them for eleven years.</p>\
       <h2>What changed</h2>\
       <p>The mill closed in 2014 and the dye works upstream stopped discharging into the \
          channel, so the water cleared and the fish returned with it.</p>\
     </article>\
     <aside>Subscribe to the newsletter</aside>\
     <footer>Copyright 2026 Example Media</footer>\
   </body></html>";

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 700.0,
            height: 900.0,
        },
    );
    page.set_page_url("https://reader.test/story".to_string());
    page.render();
    page
}

#[test]
fn reader_mode_keeps_the_article_text_and_drops_the_menu() {
    let page = page(PAGE);
    let article = extract(&page).expect("the page has an article");

    assert_eq!(article.title, "Silent spring");
    let kinds: Vec<BlockKind> = article.blocks.iter().map(|b| b.kind).collect();
    assert_eq!(
        kinds,
        vec![
            BlockKind::Heading(1),
            BlockKind::Paragraph,
            BlockKind::Heading(2),
            BlockKind::Paragraph,
        ],
        "the article's own blocks, in order, and nothing from the page around it"
    );
    let text: Vec<&str> = article.blocks.iter().map(|b| b.text.as_str()).collect();
    assert!(text[0].starts_with("Silent spring"));
    assert!(text[1].contains("herons came back"));
    assert!(
        text.iter().all(|t| !t.contains("Home")
            && !t.contains("Sports")
            && !t.contains("newsletter")
            && !t.contains("Copyright")),
        "the menu, the sidebar and the footer must not reach the reader view: {text:?}"
    );
}

#[test]
fn a_page_without_an_article_has_no_reader_view() {
    let page = page(
        "<html><body><nav><a href='/'>Home</a></nav>\
         <p>Click a story to read it.</p></body></html>",
    );
    assert!(
        extract(&page).is_none(),
        "a page with a menu and one short line is not an article"
    );
}
