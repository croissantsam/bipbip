#![cfg(feature = "ureq")]
//! A download is written to disk as it arrives and reports its progress.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use swiftforge_net::UreqFetcher;

static COUNTER: AtomicU64 = AtomicU64::new(0);

#[test]
fn a_download_writes_its_bytes_and_reports_progress() {
    let payload: Vec<u8> = (0..20_000u32).map(|index| (index % 251) as u8).collect();
    let served = payload.clone();
    let server = common::Server::serve(1, move |_| {
        common::response(
            "200 OK",
            &[("content-type", "application/octet-stream")],
            &served,
        )
    });

    let dir = std::env::temp_dir().join(format!(
        "sf-net-download-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let path: PathBuf = dir.join("payload.bin");

    let mut progress: Vec<u64> = Vec::new();
    let report = UreqFetcher::new()
        .download(&server.url("/payload.bin"), &path, |so_far| {
            progress.push(so_far)
        })
        .expect("the download completes");

    assert_eq!(report.bytes, payload.len() as u64);
    assert_eq!(
        std::fs::read(&path).expect("the file is on disk"),
        payload,
        "the bytes on disk are the bytes served"
    );
    assert!(
        progress.len() >= 2,
        "progress is reported as bytes land: {progress:?}"
    );
    assert_eq!(
        *progress.last().expect("progress was reported"),
        payload.len() as u64
    );
    let _ = std::fs::remove_dir_all(&dir);
}
