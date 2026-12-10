//! Writing a response body to a file as it arrives.
//!
//! A download is a stream copied to disk, not a body held in memory: a large
//! file then costs a buffer, and progress can be reported while it runs.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// What a finished download wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadReport {
    pub path: PathBuf,
    pub bytes: u64,
}

/// Copy `reader` into `path`, calling `progress` with the running total after
/// every chunk. A write error removes the partial file: half a file that looks
/// complete is worse than none.
pub fn download(
    mut reader: impl Read,
    path: &Path,
    mut progress: impl FnMut(u64),
) -> io::Result<DownloadReport> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(path)?;
    let mut buffer = [0u8; 8192];
    let mut total = 0u64;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                let _ = std::fs::remove_file(path);
                return Err(error);
            }
        };
        if let Err(error) = file.write_all(&buffer[..read]) {
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        total += read as u64;
        progress(total);
    }
    file.flush()?;
    Ok(DownloadReport {
        path: path.to_path_buf(),
        bytes: total,
    })
}
