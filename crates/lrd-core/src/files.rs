//! File transfer helpers: safe file names, conflict-free destinations,
//! streaming receive with SHA-256 verification.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FileError {
    #[error("invalid file name: {0}")]
    InvalidName(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("file too large")]
    TooLarge,
    #[error("checksum mismatch")]
    ChecksumMismatch,
    #[error("size mismatch: expected {expected}, got {got}")]
    SizeMismatch { expected: u64, got: u64 },
    #[error("transfer cancelled")]
    Cancelled,
}

/// Largest single file accepted (16 GiB).
pub const MAX_FILE_SIZE: u64 = 16 * 1024 * 1024 * 1024;

/// Validate a remote-supplied file name. Rejects empty names, path
/// separators, `..`, absolute paths, control characters, names that are too
/// long and Windows reserved device names. Returns only the base name.
pub fn sanitize_file_name(name: &str) -> Result<String, FileError> {
    let name = name.trim();
    if name.is_empty() || name.len() > 255 {
        return Err(FileError::InvalidName("empty or too long".into()));
    }
    if name == "." || name == ".." {
        return Err(FileError::InvalidName("relative path component".into()));
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(FileError::InvalidName("contains a path separator".into()));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(FileError::InvalidName("contains control characters".into()));
    }
    if Path::new(name).is_absolute() || name.contains(':') {
        return Err(FileError::InvalidName(
            "absolute or drive-qualified path".into(),
        ));
    }
    let stem = name.split('.').next().unwrap_or("").trim().to_uppercase();
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if reserved.contains(&stem.as_str()) {
        return Err(FileError::InvalidName("reserved device name".into()));
    }
    // Trailing dots and spaces are invalid on Windows.
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(FileError::InvalidName("trailing dot or space".into()));
    }
    Ok(name.to_string())
}

/// Choose a destination path inside `dir` without overwriting an existing
/// file. Existing files are never overwritten silently: "name (1).ext" is
/// used instead.
pub fn unique_destination(dir: &Path, file_name: &str) -> Result<PathBuf, FileError> {
    let name = sanitize_file_name(file_name)?;
    std::fs::create_dir_all(dir)?;
    // Defence in depth: the joined path must stay inside `dir`.
    let canonical_dir = std::fs::canonicalize(dir)?;
    let candidate = canonical_dir.join(&name);
    if !candidate.starts_with(&canonical_dir) {
        return Err(FileError::InvalidName(
            "path escapes destination directory".into(),
        ));
    }
    if !candidate.exists() {
        return Ok(candidate);
    }
    let path = Path::new(&name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str());
    for i in 1..10_000 {
        let new_name = match ext {
            Some(ext) => format!("{stem} ({i}).{ext}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = canonical_dir.join(&new_name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(FileError::InvalidName("too many conflicting files".into()))
}

/// Compute the SHA-256 of a file in chunks (streaming, constant memory).
pub fn sha256_file(path: &Path) -> Result<(u64, String), FileError> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// Streams a file into a writer, verifying size and SHA-256. The temporary
/// file gets a `.part` suffix and is renamed only after verification.
pub struct FileReceiver {
    dest: PathBuf,
    part: PathBuf,
    file: Option<File>,
    hasher: Sha256,
    pub size: u64,
    pub written: u64,
}

impl FileReceiver {
    pub fn new(
        dir: &Path,
        file_name: &str,
        size: u64,
        offset: u64,
    ) -> Result<FileReceiver, FileError> {
        if size > MAX_FILE_SIZE {
            return Err(FileError::TooLarge);
        }
        let dest = unique_destination(dir, file_name)?;
        let mut part_name = dest.file_name().unwrap_or_default().to_os_string();
        part_name.push(".part");
        let part = dest.with_file_name(part_name);
        let file = File::create(&part)?;
        Ok(FileReceiver {
            dest,
            part,
            file: Some(file),
            hasher: Sha256::new(),
            size,
            written: offset,
        })
    }

    pub fn write_chunk(&mut self, data: &[u8]) -> Result<(), FileError> {
        if self.written + data.len() as u64 > self.size {
            return Err(FileError::SizeMismatch {
                expected: self.size,
                got: self.written + data.len() as u64,
            });
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| FileError::Io(std::io::Error::other("file already closed")))?;
        file.write_all(data)?;
        self.hasher.update(data);
        self.written += data.len() as u64;
        Ok(())
    }

    /// Finish the transfer: verify size and checksum, then move into place.
    pub fn finish(mut self, expected_sha256: &str) -> Result<PathBuf, FileError> {
        if let Some(mut f) = self.file.take() {
            f.flush()?;
        }
        if self.written != self.size {
            let _ = std::fs::remove_file(&self.part);
            return Err(FileError::SizeMismatch {
                expected: self.size,
                got: self.written,
            });
        }
        let digest = hex::encode(self.hasher.clone().finalize());
        if !digest.eq_ignore_ascii_case(expected_sha256) {
            let _ = std::fs::remove_file(&self.part);
            return Err(FileError::ChecksumMismatch);
        }
        // Recompute unique destination in case of races while receiving.
        if self.dest.exists() {
            let dir = self.dest.parent().unwrap_or_else(|| Path::new("."));
            let name = self
                .dest
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file");
            self.dest = unique_destination(dir, name)?;
        }
        std::fs::rename(&self.part, &self.dest)?;
        Ok(self.dest.clone())
    }

    pub fn abort(self) {
        let _ = std::fs::remove_file(&self.part);
    }
}

/// Remove a partially written `.part` file when a receiver is dropped before
/// `finish` (for example when the connection is lost or a transfer is
/// cancelled). After `finish` renamed the file, `part` no longer exists.
impl Drop for FileReceiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.part);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "lrd-files-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sanitize_rejects_traversal_and_bad_names() {
        for bad in [
            "",
            "..",
            ".",
            "a/b",
            "a\\b",
            "/etc/passwd",
            "C:\\x",
            "con",
            "NUL.txt",
            "trail.",
            "nul\0byte",
            "COM1",
            "a:b",
        ] {
            assert!(sanitize_file_name(bad).is_err(), "{bad:?} must be rejected");
        }
        assert_eq!(
            sanitize_file_name("report 2024.pdf").unwrap(),
            "report 2024.pdf"
        );
        assert_eq!(sanitize_file_name("سلام.txt").unwrap(), "سلام.txt");
    }

    #[test]
    fn unique_destination_never_overwrites() {
        let dir = tmp("dest");
        let p = unique_destination(&dir, "a.txt").unwrap();
        std::fs::write(&p, b"one").unwrap();
        let q = unique_destination(&dir, "a.txt").unwrap();
        assert_ne!(p, q);
        assert_eq!(q.file_name().unwrap(), "a (1).txt");
        // path traversal cannot escape
        assert!(unique_destination(&dir, "../evil").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn receiver_verifies_checksum_and_size() {
        let dir = tmp("recv");
        let payload = b"hello file transfer payload".to_vec();
        let mut h = Sha256::new();
        h.update(&payload);
        let sha = hex::encode(h.finalize());

        let mut r = FileReceiver::new(&dir, "doc.bin", payload.len() as u64, 0).unwrap();
        for chunk in payload.chunks(5) {
            r.write_chunk(chunk).unwrap();
        }
        let path = r.finish(&sha).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);

        // checksum mismatch
        let mut r = FileReceiver::new(&dir, "bad.bin", 4, 0).unwrap();
        r.write_chunk(b"abcd").unwrap();
        assert!(matches!(r.finish("00"), Err(FileError::ChecksumMismatch)));
        assert!(!dir.join("bad.bin").exists());
        assert!(!dir.join("bad.bin.part").exists());

        // size mismatch
        let mut r = FileReceiver::new(&dir, "short.bin", 10, 0).unwrap();
        r.write_chunk(b"abcd").unwrap();
        assert!(matches!(
            r.finish(&sha),
            Err(FileError::SizeMismatch { .. })
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dropping_receiver_removes_partial_file() {
        let dir = tmp("drop");
        let mut r = FileReceiver::new(&dir, "partial.bin", 100, 0).unwrap();
        r.write_chunk(b"only part").unwrap();
        let part = dir.join("partial.bin.part");
        assert!(part.exists());
        drop(r);
        assert!(!part.exists(), "partial file must be removed on drop");
        assert!(!dir.join("partial.bin").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sha256_file_matches() {
        let dir = tmp("sha");
        let p = dir.join("x.bin");
        std::fs::write(&p, b"abc").unwrap();
        let (len, sha) = sha256_file(&p).unwrap();
        assert_eq!(len, 3);
        assert_eq!(
            sha,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
