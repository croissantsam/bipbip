//! Cache Storage is partitioned by origin and bound by a quota: a `put` is read
//! back by its request, another origin never sees it, and a refused write
//! changes nothing.

use swiftforge_origin::storage::{CacheKey, StorageError, StorageManager, StoredResponse};
use swiftforge_origin::Origin;

fn origin(url: &str) -> Origin {
    Origin::parse(url).expect("origin parses")
}

fn response(body: &str) -> StoredResponse {
    StoredResponse::new(200, "text/plain", body.as_bytes().to_vec())
}

#[test]
fn a_put_entry_is_read_back_by_its_request() {
    let site = origin("https://app.test/page");
    let mut storage = StorageManager::new();
    storage.open(&site, "v1").expect("open");

    let key = CacheKey::get("https://app.test/style.css");
    storage
        .put(&site, "v1", key.clone(), response("body{}").with_header("x-cache", "hit"))
        .expect("put");

    let hit = storage.get(&site, "v1", &key).expect("the entry is stored");
    assert_eq!(hit.status, 200);
    assert_eq!(hit.header("content-type"), Some("text/plain"));
    assert_eq!(hit.header("X-Cache"), Some("hit"));
    assert_eq!(hit.body, b"body{}");
    assert!(
        storage
            .get(&site, "v1", &CacheKey::get("https://app.test/other.css"))
            .is_none(),
        "a different request must not answer"
    );
    assert_eq!(storage.keys(&site, "v1").expect("keys"), vec![key]);
}

#[test]
fn a_put_entry_is_never_served_to_another_origin() {
    // The same cache name on another origin is a different cache, and the
    // lookup must not fall back to the first one.
    let app = origin("https://app.test/");
    let other = origin("https://other.test/");
    let mut storage = StorageManager::new();
    storage.open(&app, "v1").expect("open app");
    storage.open(&other, "v1").expect("open other");

    let key = CacheKey::get("https://app.test/index.html");
    storage
        .put(&app, "v1", key.clone(), response("<p>app</p>"))
        .expect("put");

    assert!(storage.get(&other, "v1", &key).is_none());
    assert!(storage.keys(&other, "v1").expect("keys").is_empty());
}

#[test]
fn an_opaque_origin_gets_no_cache_storage() {
    // Every opaque origin serializes to `null`, so a shared bucket would let
    // one local file read another's entries.
    let file = Origin::from_page_url("file:///tmp/a.html");
    let mut storage = StorageManager::new();
    assert_eq!(
        storage.open(&file, "v1").unwrap_err(),
        StorageError::OpaqueOrigin
    );
    assert_eq!(
        storage
            .put(&file, "v1", CacheKey::get("file:///tmp/a.html"), response("x"))
            .unwrap_err(),
        StorageError::OpaqueOrigin
    );
}

#[test]
fn a_write_past_the_quota_is_refused_and_changes_nothing() {
    // One entry costs its body plus `content-type`/`text/plain` (22 bytes), so
    // 32 + 22 fits a 64-byte budget and 60 + 22 does not.
    let site = origin("https://app.test/");
    let mut storage = StorageManager::with_limits(64, 1024);
    storage.open(&site, "v1").expect("open");

    let key = CacheKey::get("https://app.test/data.json");
    storage
        .put(&site, "v1", key.clone(), response(&"x".repeat(32)))
        .expect("the first write fits");

    let refused = storage.put(&site, "v1", key.clone(), response(&"y".repeat(60)));
    match refused {
        Err(StorageError::QuotaExceeded { used, limit }) => {
            assert_eq!(limit, 64);
            assert_eq!(used, 54, "the refusal reports the store as it was");
        }
        other => panic!("expected a quota refusal, got {other:?}"),
    }

    let kept = storage.get(&site, "v1", &key).expect("the old entry stays");
    assert_eq!(kept.body, "x".repeat(32).into_bytes());
    assert_eq!(storage.used_bytes(&site), 54);
}

#[test]
fn deleting_one_entry_frees_its_bytes_and_leaves_the_others() {
    let site = origin("https://app.test/");
    let mut storage = StorageManager::with_limits(128, 1024);
    storage.open(&site, "v1").expect("open");

    let first = CacheKey::get("https://app.test/a.png");
    let second = CacheKey::get("https://app.test/b.png");
    storage.put(&site, "v1", first.clone(), response(&"a".repeat(32))).expect("put a");
    storage.put(&site, "v1", second.clone(), response(&"b".repeat(32))).expect("put b");
    let both = storage.used_bytes(&site);
    assert_eq!(both, 108);

    assert!(storage.delete(&site, "v1", &first).expect("delete"));
    assert_eq!(storage.used_bytes(&site), 54);
    assert!(storage.get(&site, "v1", &first).is_none());
    assert!(storage.get(&site, "v1", &second).is_some());
    assert!(!storage.delete(&site, "v1", &first).expect("second delete"));
}

#[test]
fn a_put_into_a_cache_that_was_never_opened_is_refused() {
    let site = origin("https://app.test/");
    let mut storage = StorageManager::new();
    assert_eq!(
        storage
            .put(&site, "missing", CacheKey::get("https://app.test/a"), response("x"))
            .unwrap_err(),
        StorageError::NoSuchCache("missing".to_string())
    );
    assert_eq!(storage.used_bytes(&site), 0);
}
