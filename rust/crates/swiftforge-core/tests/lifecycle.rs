//! Unit tests for the core lifecycle.

use swiftforge_core::{Browser, BrowserConfig, PageState};

#[test]
fn create_and_destroy_page() {
    let mut b = Browser::new(BrowserConfig::default());
    assert_eq!(b.page_count(), 0);
    let id = b.create_page();
    assert_eq!(b.page_count(), 1);
    assert_eq!(b.page(id).unwrap().state(), PageState::Created);
    b.destroy_page(id).unwrap();
    assert_eq!(b.page_count(), 0);
    assert!(b.destroy_page(id).is_err());
}

#[test]
fn navigate_transitions_then_unimplemented() {
    let mut b = Browser::new(BrowserConfig::default());
    let id = b.create_page();
    let page = b.page_mut(id).unwrap();
    let err = page.navigate("https://example.com/").unwrap_err();
    assert!(matches!(err, swiftforge_core::Error::Unimplemented(_)));
    assert_eq!(page.url(), Some("https://example.com/"));
    assert_eq!(page.state(), PageState::Closed);
}

#[test]
fn viewport_update() {
    let mut b = Browser::new(BrowserConfig::default());
    let id = b.create_page();
    let page = b.page_mut(id).unwrap();
    page.set_viewport(1024, 768, 2.0);
    let vp = page.viewport();
    assert_eq!(vp.width, 1024);
    assert_eq!(vp.height, 768);
    assert_eq!(vp.device_scale_factor, 2.0);
}