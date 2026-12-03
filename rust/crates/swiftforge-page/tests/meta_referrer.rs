//! `<meta name="referrer">` on a page built directly (the renderer path): the
//! meta applies only when no response header named a policy, the last
//! understood `<meta>` wins, and an unknown content changes nothing.

use swiftforge_origin::ReferrerPolicy;
use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(html, Viewport {
        width: 400.0,
        height: 300.0,
    });
    page.set_page_url("https://a.example/page.html".to_string());
    page
}

#[test]
fn the_meta_sets_the_documents_policy() {
    let mut page = page(
        "<html><head><meta name='referrer' content='no-referrer'></head><body></body></html>",
    );
    assert_eq!(page.referrer_policy(), None, "no policy yet");
    page.apply_meta_referrer_policy();
    assert_eq!(page.referrer_policy(), Some(ReferrerPolicy::NoReferrer));
}

#[test]
fn a_response_header_still_wins() {
    let mut page = page(
        "<html><head><meta name='referrer' content='unsafe-url'></head><body></body></html>",
    );
    // The header named a policy first, so the `<meta>` must not raise it.
    page.set_referrer_policy(ReferrerPolicy::NoReferrer);
    page.apply_meta_referrer_policy();
    assert_eq!(page.referrer_policy(), Some(ReferrerPolicy::NoReferrer));
}

#[test]
fn the_last_understood_meta_wins_and_an_unknown_one_is_skipped() {
    let mut page = page(
        "<html><head>\
         <meta name='referrer' content='same-origin'>\
         <meta name='referrer' content='not-a-policy'>\
         </head><body></body></html>",
    );
    page.apply_meta_referrer_policy();
    assert_eq!(
        page.referrer_policy(),
        Some(ReferrerPolicy::SameOrigin),
        "an unknown token must not cancel the understood one"
    );
}

#[test]
fn a_meta_that_is_not_about_the_referrer_is_ignored() {
    let mut page = page(
        "<html><head><meta name='viewport' content='width=device-width'></head><body></body></html>",
    );
    page.apply_meta_referrer_policy();
    assert_eq!(page.referrer_policy(), None);
}
