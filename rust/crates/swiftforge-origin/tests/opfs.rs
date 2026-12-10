//! OPFS: a written file is read back by a later document of the same origin,
//! another origin never sees it, a path cannot leave the origin's tree, and a
//! write past the quota leaves the previous bytes in place.

use std::path::PathBuf;

use swiftforge_origin::storage::{StorageError, StorageManager};
use swiftforge_origin::Origin;

fn origin(url: &str) -> Origin {
    Origin::parse(url).expect("origin parses")
}

/// A scratch root under the system temp folder, removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("sf-opfs-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_written_file_is_read_back_by_a_later_document() {
    // One document writes; the next document (here: a new manager over the
    // same root, which is what a restart looks like) reads the bytes back.
    let root = TempDir::new();
    let site = origin("https://app.test/");
    {
        let mut first = StorageManager::open_in(&root.0).expect("open the storage root");
        first
            .write_file(&site, "/notes/today.txt", b"hello".to_vec())
            .expect("write");
    }

    let later = StorageManager::open_in(&root.0).expect("reopen the storage root");
    assert_eq!(later.read_file(&site, "notes/today.txt"), Some(&b"hello"[..]));
    assert_eq!(later.list(&site, "notes"), vec!["today.txt".to_string()]);
    assert_eq!(later.read_file(&site, "/notes/today.txt"), Some(&b"hello"[..]));
}

#[test]
fn another_origin_never_sees_the_file() {
    let root = TempDir::new();
    let app = origin("https://app.test/");
    let other = origin("https://other.test/");
    {
        let mut first = StorageManager::open_in(&root.0).expect("open");
        first
            .write_file(&app, "notes/today.txt", b"private".to_vec())
            .expect("write");
    }

    let later = StorageManager::open_in(&root.0).expect("reopen");
    assert!(later.read_file(&other, "notes/today.txt").is_none());
    assert!(later.list(&other, "notes").is_empty());
    assert_eq!(later.read_file(&app, "notes/today.txt"), Some(&b"private"[..]));
}

#[test]
fn a_path_that_climbs_out_of_the_tree_is_refused() {
    let site = origin("https://app.test/");
    let mut storage = StorageManager::new();
    for path in ["../escape.txt", "a/../../b.txt", "/", "", "a//b.txt", "./a.txt"] {
        match storage.write_file(&site, path, b"x".to_vec()) {
            Err(StorageError::InvalidPath(refused)) => assert_eq!(refused, path),
            other => panic!("{path} must be refused, got {other:?}"),
        }
    }
    assert_eq!(storage.used_bytes(&site), 0);
}

#[test]
fn a_write_past_the_quota_leaves_the_previous_bytes() {
    let site = origin("https://app.test/");
    let mut storage = StorageManager::with_limits(64, 1024);
    storage
        .write_file(&site, "a.txt", vec![b'a'; 60])
        .expect("the first write fits");

    match storage.write_file(&site, "a.txt", vec![b'b'; 100]) {
        Err(StorageError::QuotaExceeded { limit, .. }) => assert_eq!(limit, 64),
        other => panic!("expected a quota refusal, got {other:?}"),
    }
    assert_eq!(storage.read_file(&site, "a.txt"), Some(&[b'a'; 60][..]));
    assert_eq!(storage.used_bytes(&site), 60);
}

#[test]
fn listing_stops_at_the_origin_directory() {
    let site = origin("https://app.test/");
    let mut storage = StorageManager::new();
    storage.write_file(&site, "a/one.txt", b"1".to_vec()).expect("write");
    storage.write_file(&site, "a/b/two.txt", b"2".to_vec()).expect("write");
    assert_eq!(storage.list(&site, "a"), vec!["one.txt".to_string()]);
    assert_eq!(storage.list(&site, "a/b"), vec!["two.txt".to_string()]);
    assert!(
        storage.list(&site, "").is_empty(),
        "both files live under a/, so the root holds no file"
    );
}

#[test]
fn clearing_an_origin_removes_its_files_from_disk() {
    let root = TempDir::new();
    let site = origin("https://app.test/");
    let mut storage = StorageManager::open_in(&root.0).expect("open");
    storage
        .write_file(&site, "notes/today.txt", b"hello".to_vec())
        .expect("write");
    storage.clear_origin(&site);

    assert!(storage.read_file(&site, "notes/today.txt").is_none());
    assert_eq!(storage.total_bytes(), 0);
    let later = StorageManager::open_in(&root.0).expect("reopen");
    assert!(later.read_file(&site, "notes/today.txt").is_none());
}
