//! Local secret storage helpers: device identity key and password setup.

use crate::config::Paths;
use lrd_crypto::Identity;
use std::path::Path;

/// Magic prefix for a DPAPI-protected identity seed on Windows.
#[cfg(windows)]
const DPAPI_MAGIC: &[u8; 6] = b"DPAPI1";

/// Decode the raw identity file content into a 32-byte seed.
fn decode_identity(bytes: &[u8]) -> Option<[u8; 32]> {
    if let Ok(seed) = <[u8; 32]>::try_from(bytes) {
        return Some(seed);
    }
    #[cfg(windows)]
    {
        if bytes.starts_with(DPAPI_MAGIC) {
            let plain =
                lrd_platform::protect::unprotect_secret(&bytes[DPAPI_MAGIC.len()..]).ok()?;
            return <[u8; 32]>::try_from(plain.as_slice()).ok();
        }
    }
    None
}

/// Load the device identity from `path`, creating a new one if absent.
/// On Unix the file is created with mode 0600. On Windows the seed is
/// protected with DPAPI for the current user.
pub fn load_or_create_identity(paths: &Paths) -> std::io::Result<Identity> {
    let path = paths.identity_file();
    if let Ok(bytes) = std::fs::read(&path) {
        if let Some(seed) = decode_identity(&bytes) {
            return Ok(Identity::from_seed(seed));
        }
        // Corrupt key file: preserve it and create a new identity.
        let _ = std::fs::rename(&path, path.with_extension("key.corrupt"));
    }
    let id = Identity::generate();
    write_identity(&path, &id)?;
    Ok(id)
}

pub fn write_identity(path: &Path, id: &Identity) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Create with restrictive permissions from the start on Unix.
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(&id.seed())?;
    }
    #[cfg(windows)]
    {
        let protected =
            lrd_platform::protect::protect_secret(&id.seed()).map_err(std::io::Error::other)?;
        let mut bytes = Vec::with_capacity(DPAPI_MAGIC.len() + protected.len());
        bytes.extend_from_slice(DPAPI_MAGIC);
        bytes.extend_from_slice(&protected);
        std::fs::write(path, bytes)?;
        crate::config::restrict_permissions(path);
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::write(path, id.seed())?;
        crate::config::restrict_permissions(path);
    }
    Ok(())
}

/// Load the identity saved at an explicit path (used by tests).
pub fn load_identity_at(path: &Path) -> Option<Identity> {
    let bytes = std::fs::read(path).ok()?;
    let seed = decode_identity(&bytes)?;
    Some(Identity::from_seed(seed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_file_roundtrip_and_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "lrd-secrets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = Paths {
            config_dir: dir.clone(),
            data_dir: dir.join("data"),
        };
        let id = load_or_create_identity(&paths).unwrap();
        let again = load_or_create_identity(&paths).unwrap();
        assert_eq!(id.device_id(), again.device_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(paths.identity_file())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        // Corrupt key file is replaced with a new identity.
        std::fs::write(paths.identity_file(), b"short").unwrap();
        let id2 = load_or_create_identity(&paths).unwrap();
        assert_ne!(id.device_id(), id2.device_id());
        assert!(dir.join("identity.key.corrupt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
