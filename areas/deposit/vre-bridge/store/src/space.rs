//! [`free_space`]: how much room a location's file system has, by `statvfs`.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::{io_error, Result};

/// One file system's room as an unprivileged process sees it, and the device the path lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    /// The bytes an unprivileged process may still write (`f_bavail`): blocks reserved for root
    /// are not counted.
    pub free: u64,
    /// The file system's size in bytes.
    pub total: u64,
    /// `st_dev` of `path`: two paths with the same device and total are on one file system.
    pub device: u64,
}

impl Space {
    #[must_use]
    pub fn used(self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

/// The room on the file system that holds `path`.
///
/// # Errors
///
/// [`StoreError::Io`](crate::StoreError::Io) when `path` cannot be read, a missing one included.
pub fn free_space(path: &Path) -> Result<Space> {
    let device = std::fs::metadata(path).map_err(io_error(path))?.dev();
    let vfs = rustix::fs::statvfs(path).map_err(|e| io_error(path)(e.into()))?;
    Ok(Space {
        free: vfs.f_bavail.saturating_mul(vfs.f_frsize),
        total: vfs.f_blocks.saturating_mul(vfs.f_frsize),
        device,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StoreError;

    #[test]
    fn test_free_space_temp_dir_returns_free_total_and_device() {
        let dir = tempfile::tempdir().expect("tempdir");
        let space = free_space(dir.path()).expect("free space");
        assert!(space.total > 0, "{space:?}");
        assert!(space.free <= space.total, "{space:?}");
        assert_eq!(space.used(), space.total - space.free);
        assert_eq!(space.device, std::fs::metadata(dir.path()).unwrap().dev());

        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).expect("create");
        let same = free_space(&inner).expect("free space");
        assert_eq!((same.device, same.total), (space.device, space.total));
    }

    #[test]
    fn test_free_space_missing_path_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing");
        assert!(matches!(free_space(&missing), Err(StoreError::Io { path, .. }) if path == missing));
    }
}
