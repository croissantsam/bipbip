//! The disk cache lives on the user's disk: it must come back after a restart,
//! stay inside its budget, and never answer another origin's request.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use swiftforge_net::{DiskCache, Response};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "sf-net-cache-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("temp root");
    root
}

fn response(body: &[u8]) -> Response {
    Response {
        status: 200,
        url: String::new(),
        headers: vec![
            ("content-type".into(), "text/html; charset=utf-8".into()),
            ("etag".into(), "\"v1\"".into()),
        ],
        body: body.to_vec(),
    }
}

#[test]
fn a_disk_entry_answers_a_request_after_a_restart() {
    let root = temp_root("restart");
    {
        let cache = DiskCache::new(&root, 1 << 20);
        cache
            .put("https://a.example/x", &response(b"hello"), 100)
            .expect("the entry is written");
    }

    // A new cache object is what a restart looks like: nothing in memory.
    let cache = DiskCache::new(&root, 1 << 20);
    let entry = cache.get("https://a.example/x").expect("the entry survives");

    assert_eq!(entry.body, b"hello".to_vec());
    assert_eq!(entry.etag(), Some("\"v1\""));
    assert_eq!(
        entry.validators(),
        vec![("if-none-match".to_string(), "\"v1\"".to_string())]
    );
    assert_eq!(entry.resource().text(), "hello");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_cached_entry_is_never_served_to_another_origin() {
    let root = temp_root("origins");
    let cache = DiskCache::new(&root, 1 << 20);
    cache
        .put("https://a.example/x", &response(b"a"), 1)
        .expect("put");

    assert!(
        cache.get("https://b.example/x").is_none(),
        "another host must not read the entry"
    );
    assert!(
        cache.get("http://a.example/x").is_none(),
        "another scheme is another origin"
    );
    assert!(
        cache.get("https://a.example:8443/x").is_none(),
        "another port is another origin"
    );
    assert!(cache.get("https://a.example/x").is_some());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_file_copied_into_the_wrong_origin_directory_is_still_not_an_answer() {
    let root = temp_root("copied");
    let cache = DiskCache::new(&root, 1 << 20);
    cache
        .put("https://a.example/x", &response(b"a"), 1)
        .expect("put");

    // Move the file into another origin's directory, as a corrupted or hostile
    // cache would: the URL inside the file still has to match the request.
    let files: Vec<PathBuf> = walk(&root);
    assert_eq!(files.len(), 1, "one entry was written");
    let stolen = root.join("https__b.example__443");
    std::fs::create_dir_all(&stolen).expect("origin dir");
    std::fs::rename(&files[0], stolen.join("entry.entry")).expect("move");

    assert!(
        cache.get("https://b.example/x").is_none(),
        "an entry that names another URL must not answer"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_cache_drops_the_oldest_entries_to_stay_under_its_limit() {
    let root = temp_root("limit");
    let cache = DiskCache::new(&root, 1200);
    let body = vec![b'x'; 300];
    for index in 0..10 {
        cache
            .put(&format!("https://a.example/{index}"), &response(&body), index)
            .expect("put");
    }

    assert!(
        cache.total_bytes() <= 1200,
        "the cache is bounded: {} bytes",
        cache.total_bytes()
    );
    assert!(cache.len() >= 1, "the newest entry is kept");
    assert!(
        cache.get("https://a.example/9").is_some(),
        "the newest entry survives eviction"
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}
