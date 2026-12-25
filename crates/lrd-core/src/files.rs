//! File transfer helpers: safe file names, conflict-free destinations,
//! streaming receive with SHA-256 verification and race-free finalization.
//!
//! On Unix the receiver opens the destination directory once, creates a
//! random temporary file with `O_CREAT|O_EXCL|O_NOFOLLOW` relative to that
//! directory descriptor, and finalizes with `linkat` (which fails atomically
//! if the destination exists) followed by `unlinkat`. The receiver never
//! follows a symlink and never overwrites an existing file.
//!
//! On Windows the same policy uses `create_new`, random temporary names and
//! `hard_link` for atomic no-overwrite finalization.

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

/// Build the `index`-th conflict-free candidate name: `name`, `name (1)`, ...
fn candidate_name(name: &str, index: u32) -> String {
    if index == 0 {
        return name.to_string();
    }
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    match path.extension().and_then(|s| s.to_str()) {
        Some(ext) => format!("{stem} ({index}).{ext}"),
        None => format!("{stem} ({index})"),
    }
}

/// Choose a destination path inside `dir` without overwriting an existing
/// file. Existing files are never overwritten silently: "name (1).ext" is
/// used instead. This check is advisory for display/preflight; the actual
/// reservation happens atomically in [`FileReceiver::finish`].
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
    for i in 0..10_000u32 {
        let candidate = canonical_dir.join(candidate_name(&name, i));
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

fn random_hex_16() -> String {
    use rand_core::RngCore;
    let mut b = [0u8; 16];
    rand_core::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// Streams a file into a writer, verifying size and SHA-256. Writes go to a
/// random temporary file in the receive directory. The final name is
/// reserved only after verification and never replaces an existing entry.
pub struct FileReceiver {
    dir: PathBuf,
    name: String,
    temp_name: String,
    file: Option<File>,
    hasher: Sha256,
    pub size: u64,
    pub written: u64,
    finalized: bool,
    #[cfg(unix)]
    dir_fd: std::os::unix::io::RawFd,
}

impl FileReceiver {
    pub fn new(dir: &Path, file_name: &str, size: u64) -> Result<FileReceiver, FileError> {
        if size > MAX_FILE_SIZE {
            return Err(FileError::TooLarge);
        }
        let name = sanitize_file_name(file_name)?;
        std::fs::create_dir_all(dir)?;
        let dir_abs = std::fs::canonicalize(dir)?;

        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            use std::os::unix::io::{FromRawFd, RawFd};
            let c_dir = CString::new(dir_abs.as_os_str().as_bytes())
                .map_err(|_| FileError::InvalidName("invalid directory path".into()))?;
            // SAFETY: c_dir is a valid NUL-terminated path; flags are constants.
            let fd: RawFd = unsafe {
                libc::open(
                    c_dir.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(FileError::Io(std::io::Error::last_os_error()));
            }
            let dir_fd = DirFd(fd);
            for _ in 0..8 {
                let temp_name = format!(".lrd-{}.part", random_hex_16());
                let c_temp = CString::new(temp_name.as_str())
                    .map_err(|_| FileError::InvalidName("invalid temporary name".into()))?;
                // SAFETY: c_temp is valid; mode 0600; O_EXCL and O_NOFOLLOW
                // prevent following attacker-controlled symlinks or reusing
                // an existing file.
                let raw = unsafe {
                    libc::openat(
                        dir_fd.0,
                        c_temp.as_ptr(),
                        libc::O_WRONLY
                            | libc::O_CREAT
                            | libc::O_EXCL
                            | libc::O_NOFOLLOW
                            | libc::O_CLOEXEC,
                        0o600 as libc::c_uint,
                    )
                };
                if raw < 0 {
                    let e = std::io::Error::last_os_error();
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        continue;
                    }
                    return Err(FileError::Io(e));
                }
                // SAFETY: raw is a newly opened descriptor we own.
                let file = unsafe { File::from_raw_fd(raw) };
                let dir_fd = dir_fd.into_raw();
                return Ok(FileReceiver {
                    dir: dir_abs,
                    name,
                    temp_name,
                    file: Some(file),
                    hasher: Sha256::new(),
                    size,
                    written: 0,
                    finalized: false,
                    dir_fd,
                });
            }
            Err(FileError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "cannot create a unique temporary file",
            )))
        }
        #[cfg(not(unix))]
        {
            for _ in 0..8 {
                let temp_name = format!(".lrd-{}.part", random_hex_16());
                let path = dir_abs.join(&temp_name);
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(file) => {
                        crate::config::restrict_permissions(&path);
                        return Ok(FileReceiver {
                            dir: dir_abs,
                            name,
                            temp_name,
                            file: Some(file),
                            hasher: Sha256::new(),
                            size,
                            written: 0,
                            finalized: false,
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(FileError::Io(e)),
                }
            }
            Err(FileError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "cannot create a unique temporary file",
            )))
        }
    }

    pub fn write_chunk(&mut self, data: &[u8]) -> Result<(), FileError> {
        let next = self
            .written
            .checked_add(data.len() as u64)
            .ok_or(FileError::SizeMismatch {
                expected: self.size,
                got: u64::MAX,
            })?;
        if next > self.size {
            return Err(FileError::SizeMismatch {
                expected: self.size,
                got: next,
            });
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| FileError::Io(std::io::Error::other("file already closed")))?;
        file.write_all(data)?;
        self.hasher.update(data);
        self.written = next;
        Ok(())
    }

    /// Finish the transfer: verify size and checksum, then atomically move
    /// into place under a name that does not exist yet.
    pub fn finish(mut self, expected_sha256: &str) -> Result<PathBuf, FileError> {
        if let Some(mut f) = self.file.take() {
            f.flush()?;
        }
        if self.written != self.size {
            return Err(FileError::SizeMismatch {
                expected: self.size,
                got: self.written,
            });
        }
        let digest = hex::encode(self.hasher.clone().finalize());
        if !digest.eq_ignore_ascii_case(expected_sha256) {
            return Err(FileError::ChecksumMismatch);
        }

        #[cfg(unix)]
        {
            use std::ffi::CString;
            let c_temp = CString::new(self.temp_name.as_str())
                .map_err(|_| FileError::InvalidName("invalid temporary name".into()))?;
            for i in 0..10_000u32 {
                let candidate = candidate_name(&self.name, i);
                let c_dest = CString::new(candidate.as_str())
                    .map_err(|_| FileError::InvalidName("invalid destination name".into()))?;
                // SAFETY: both C strings are valid and relative to dir_fd.
                // linkat fails atomically with EEXIST instead of overwriting.
                let rc = unsafe {
                    libc::linkat(
                        self.dir_fd,
                        c_temp.as_ptr(),
                        self.dir_fd,
                        c_dest.as_ptr(),
                        0,
                    )
                };
                if rc == 0 {
                    // SAFETY: temporary name is a valid C string in dir_fd.
                    unsafe { libc::unlinkat(self.dir_fd, c_temp.as_ptr(), 0) };
                    self.finalized = true;
                    let dest = self.dir.join(&candidate);
                    let fd = self.dir_fd;
                    self.dir_fd = -1;
                    DirFd(fd).close();
                    return Ok(dest);
                }
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    continue;
                }
                return Err(FileError::Io(e));
            }
            Err(FileError::InvalidName("too many conflicting files".into()))
        }
        #[cfg(not(unix))]
        {
            for i in 0..10_000u32 {
                let candidate = candidate_name(&self.name, i);
                let dest = self.dir.join(&candidate);
                let temp = self.dir.join(&self.temp_name);
                match std::fs::hard_link(&temp, &dest) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(&temp);
                        self.finalized = true;
                        return Ok(dest);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(FileError::Io(e)),
                }
            }
            Err(FileError::InvalidName("too many conflicting files".into()))
        }
    }

    pub fn abort(self) {
        drop(self);
    }
}

#[cfg(unix)]
struct DirFd(std::os::unix::io::RawFd);

#[cfg(unix)]
impl DirFd {
    fn into_raw(self) -> std::os::unix::io::RawFd {
        let fd = self.0;
        std::mem::forget(self);
        fd
    }
    fn close(self) {
        if self.0 >= 0 {
            // SAFETY: descriptor is owned by this guard.
            unsafe { libc::close(self.0) };
        }
    }
}

#[cfg(unix)]
impl Drop for DirFd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe { libc::close(self.0) };
        }
    }
}

/// Remove the temporary file when a receiver is dropped before `finish`
/// (cancellation, connection loss, write error). After `finish` succeeded
/// the flag prevents the temporary file from being touched again.
impl Drop for FileReceiver {
    fn drop(&mut self) {
        self.file.take();
        if !self.finalized {
            #[cfg(unix)]
            {
                use std::ffi::CString;
                if self.dir_fd >= 0 {
                    if let Ok(c_temp) = CString::new(self.temp_name.as_str()) {
                        // SAFETY: valid C string relative to the owned dir fd.
                        unsafe { libc::unlinkat(self.dir_fd, c_temp.as_ptr(), 0) };
                    }
                }
            }
            #[cfg(not(unix))]
            {
                let _ = std::fs::remove_file(self.dir.join(&self.temp_name));
            }
        }
        #[cfg(unix)]
        if self.dir_fd >= 0 {
            // SAFETY: descriptor is owned by this receiver.
            unsafe { libc::close(self.dir_fd) };
            self.dir_fd = -1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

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

    fn sha(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        hex::encode(h.finalize())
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
        let s = sha(&payload);

        let mut r = FileReceiver::new(&dir, "doc.bin", payload.len() as u64).unwrap();
        for chunk in payload.chunks(5) {
            r.write_chunk(chunk).unwrap();
        }
        let path = r.finish(&s).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);

        // checksum mismatch
        let mut r = FileReceiver::new(&dir, "bad.bin", 4).unwrap();
        r.write_chunk(b"abcd").unwrap();
        assert!(matches!(r.finish("00"), Err(FileError::ChecksumMismatch)));
        assert!(!dir.join("bad.bin").exists());
        assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")));

        // size mismatch
        let mut r = FileReceiver::new(&dir, "short.bin", 10).unwrap();
        r.write_chunk(b"abcd").unwrap();
        assert!(matches!(r.finish(&s), Err(FileError::SizeMismatch { .. })));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dropping_receiver_removes_partial_file() {
        let dir = tmp("drop");
        let mut r = FileReceiver::new(&dir, "partial.bin", 100).unwrap();
        r.write_chunk(b"only part").unwrap();
        let tmp_name = r.temp_name.clone();
        assert!(dir.join(&tmp_name).exists());
        assert!(!dir.join("partial.bin.part").exists());
        drop(r);
        assert!(!dir.join(&tmp_name).exists(), "temp file must be removed");
        assert!(!dir.join("partial.bin").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn zero_byte_and_oversized_files() {
        let dir = tmp("zero");
        let r = FileReceiver::new(&dir, "empty.bin", 0).unwrap();
        let p = r.finish(&sha(b"")).unwrap();
        assert_eq!(std::fs::read(&p).unwrap().len(), 0);
        assert!(matches!(
            FileReceiver::new(&dir, "huge.bin", MAX_FILE_SIZE + 1),
            Err(FileError::TooLarge)
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn existing_destination_and_temp_are_never_overwritten() {
        let dir = tmp("conflict");
        std::fs::write(dir.join("a.txt"), b"original").unwrap();
        // Pre-existing file that looks like a temporary file.
        std::fs::write(dir.join("a.txt.part"), b"keep").unwrap();
        let data = b"new";
        let mut r = FileReceiver::new(&dir, "a.txt", data.len() as u64).unwrap();
        r.write_chunk(data).unwrap();
        let p = r.finish(&sha(data)).unwrap();
        assert_eq!(p.file_name().unwrap(), "a (1).txt");
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"original");
        assert_eq!(std::fs::read(p).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("a.txt.part")).unwrap(), b"keep");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed_or_overwritten() {
        use std::os::unix::fs::symlink;
        let dir = tmp("symlink");
        let outside = tmp("symlink-outside");
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, b"do not touch").unwrap();
        // Destination name is a symlink pointing outside the receive dir.
        symlink(&secret, dir.join("target.txt")).unwrap();
        // Temp candidate is a symlink too.
        symlink(&secret, dir.join("target.txt.part")).unwrap();
        let data = b"incoming";
        let mut r = FileReceiver::new(&dir, "target.txt", data.len() as u64).unwrap();
        r.write_chunk(data).unwrap();
        let p = r.finish(&sha(data)).unwrap();
        assert_ne!(p, dir.join("target.txt"));
        assert_eq!(p.file_name().unwrap(), "target (1).txt");
        assert_eq!(std::fs::read(&secret).unwrap(), b"do not touch");
        assert_eq!(std::fs::read(&p).unwrap(), b"incoming");
        // A pre-existing temp-named symlink cannot be used because temp names
        // are random and O_EXCL fails on any existing entry.
        let mut r = FileReceiver::new(&dir, "other.txt", 1).unwrap();
        assert!(r.write_chunk(b"x").is_ok());
        assert!(r.finish(&sha(b"x")).is_ok());
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    #[test]
    fn simultaneous_receivers_reserve_distinct_names() {
        let dir = tmp("race");
        let data = b"same payload".to_vec();
        let s = sha(&data);
        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let dir = dir.clone();
            let data = data.clone();
            let s = s.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                let mut r = FileReceiver::new(&dir, "same.bin", data.len() as u64).unwrap();
                r.write_chunk(&data).unwrap();
                barrier.wait();
                r.finish(&s).unwrap()
            }));
        }
        let mut paths: Vec<PathBuf> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), 4, "each receiver must get its own name");
        for p in paths {
            assert_eq!(std::fs::read(&p).unwrap(), data);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn write_failure_and_permission_denied_clean_up() {
        let dir = tmp("fail");
        // Writing past the declared size fails and cleaning up leaves no file.
        let mut r = FileReceiver::new(&dir, "too-much.bin", 2).unwrap();
        r.write_chunk(b"ab").unwrap();
        assert!(r.write_chunk(b"c").is_err());
        drop(r);
        assert!(!dir.join("too-much.bin").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // Unwritable directory.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = tmp("readonly");
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
            let res = FileReceiver::new(&ro, "x.bin", 1);
            // Root ignores directory permissions; accept either outcome but
            // never a panic.
            if let Ok(mut r) = res {
                let _ = r.write_chunk(b"x");
                let _ = r.finish(&sha(b"x"));
            }
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::remove_dir_all(&ro).ok();
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sha256_file_matches() {
        let dir = tmp("sha");
        let p = dir.join("x.bin");
        std::fs::write(&p, b"abc").unwrap();
        let (len, s) = sha256_file(&p).unwrap();
        assert_eq!(len, 3);
        assert_eq!(
            s,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
