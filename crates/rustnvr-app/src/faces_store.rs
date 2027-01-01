//! Reference-face thumbnails of the built-in face recognition (issue #47):
//! `<root>/.faces/<id>.jpg`. The folder starts with a dot, so the scans of
//! the recordings (retention, index) skip it, as `.captures` and `.rustnvr`.
//!
//! The database keeps the relative path of each thumbnail (`.faces/<id>.jpg`);
//! these helpers write, read and delete the file. Blocking.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Folder of the reference thumbnails, at the root of a destination.
pub const DIR: &str = ".faces";

/// A counter so two thumbnails written in the same millisecond differ.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_owned())
}

/// A thumbnail relative path is exactly `.faces/<name>.jpg`, `<name>` being
/// ASCII letters, digits, `-` or `_`: nothing that could escape the folder.
fn is_valid_relative(rel: &str) -> bool {
    rel.strip_prefix(DIR)
        .and_then(|r| r.strip_prefix('/'))
        .and_then(|r| r.strip_suffix(".jpg"))
        .is_some_and(|name| {
            !name.is_empty()
                && name.len() < 80
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
}

/// Writes `jpeg` as a new thumbnail and returns its path relative to `root`
/// (`.faces/<id>.jpg`), to store in the database.
pub fn write(root: &Path, jpeg: &[u8], now_ms: i64) -> io::Result<String> {
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = format!("{now_ms:013}-{seq:08x}");
    let rel = format!("{DIR}/{name}.jpg");
    // The name is ours, but stay consistent with the reader's rule.
    debug_assert!(is_valid_relative(&rel));
    std::fs::write(dir.join(format!("{name}.jpg")), jpeg)?;
    Ok(rel)
}

/// The absolute path of a stored thumbnail, if its relative path is valid.
pub fn path(root: &Path, rel: &str) -> io::Result<PathBuf> {
    if !is_valid_relative(rel) {
        return Err(invalid("chemin de vignette invalide"));
    }
    Ok(root.join(rel))
}

/// Reads a thumbnail's bytes.
pub fn read(root: &Path, rel: &str) -> io::Result<Vec<u8>> {
    std::fs::read(path(root, rel)?)
}

/// Deletes a thumbnail; a missing file is not an error.
pub fn delete(root: &Path, rel: &str) -> io::Result<()> {
    match std::fs::remove_file(path(root, rel)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_reads_and_rejects_bad_paths() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path();
        let rel = write(root, b"jpegbytes", 1_700_000_000_000).expect("write");
        assert!(rel.starts_with(".faces/") && rel.ends_with(".jpg"));
        assert_eq!(read(root, &rel).expect("read"), b"jpegbytes");
        // Two writes differ.
        let rel2 = write(root, b"x", 1_700_000_000_000).expect("write2");
        assert_ne!(rel, rel2);
        // Traversal and odd names are refused.
        assert!(path(root, ".faces/../secret.jpg").is_err());
        assert!(path(root, ".faces/a/b.jpg").is_err());
        assert!(path(root, "other/a.jpg").is_err());
        assert!(path(root, ".faces/a.png").is_err());
        // Delete is idempotent.
        delete(root, &rel).expect("delete");
        delete(root, &rel).expect("delete again");
        assert!(read(root, &rel).is_err());
    }
}
