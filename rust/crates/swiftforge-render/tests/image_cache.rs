//! The decoded-image cache must stay bounded: it lives for the whole process,
//! so an unbounded map would leak memory on every page (and on every distinct
//! inline-SVG markup) for as long as the browser runs.

use swiftforge_render::{ImageStore, IMAGE_CACHE_BUDGET, IMAGE_CACHE_ENTRIES};

#[test]
fn the_oldest_entry_is_evicted_past_the_entry_limit() {
    let mut store = ImageStore::new();
    for i in 0..IMAGE_CACHE_ENTRIES + 2 {
        store.insert_decoded(format!("img{i}"), (1, 1, vec![0; 4]));
    }
    assert_eq!(store.len(), IMAGE_CACHE_ENTRIES);
    assert!(store.get("img0").is_none(), "the first insertion is gone");
    assert!(store.get("img1").is_none(), "eviction is in insertion order");
    assert!(store.get(&format!("img{}", IMAGE_CACHE_ENTRIES + 1)).is_some());
    assert_eq!(store.decoded_bytes(), IMAGE_CACHE_ENTRIES * 4);
}

#[test]
fn the_oldest_entry_is_evicted_past_the_byte_budget() {
    let mut store = ImageStore::new();
    let half = IMAGE_CACHE_BUDGET / 2 + 1;
    store.insert_decoded("a".to_string(), (1, 1, vec![0; half]));
    store.insert_decoded("b".to_string(), (1, 1, vec![0; half]));
    assert!(store.get("a").is_none());
    assert!(store.get("b").is_some(), "the entry just inserted is kept");
    assert_eq!(store.decoded_bytes(), half);
}

#[test]
fn re_inserting_a_key_replaces_its_pixels_and_their_size() {
    let mut store = ImageStore::new();
    store.insert_decoded("a".to_string(), (1, 1, vec![0; 8]));
    store.insert_decoded("b".to_string(), (1, 1, vec![0; 4]));
    store.insert_decoded("a".to_string(), (1, 1, vec![9; 4]));
    assert_eq!(store.len(), 2, "the key is not duplicated");
    assert_eq!(store.decoded_bytes(), 8);
    assert_eq!(store.get("a").unwrap().2, vec![9; 4]);
}
