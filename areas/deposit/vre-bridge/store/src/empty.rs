use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

use shared_names::is_shortcode;

use crate::lock::replace;
use crate::recovery::unlisted;
use crate::{io_error, sync_dir, Result, StoreError};

#[derive(Debug, Clone)]
pub struct EmptyRecords {
    prefix: PathBuf,
}

impl EmptyRecords {
    #[must_use]
    pub fn beside(lock_file: &Path) -> Self {
        let mut prefix = OsString::from(lock_file.as_os_str());
        prefix.push(".empty.");
        Self { prefix: PathBuf::from(prefix) }
    }

    fn path(&self, shortcode: &str) -> Result<PathBuf> {
        if !is_shortcode(shortcode) {
            return Err(StoreError::Shortcode(shortcode.to_owned()));
        }
        let mut path = OsString::from(self.prefix.as_os_str());
        path.push(shortcode);
        Ok(PathBuf::from(path))
    }

    #[must_use]
    pub fn read(&self, shortcode: &str) -> Option<String> {
        let path = self.path(shortcode).ok()?;
        match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "an empty project's record cannot be read");
                None
            }
        }
    }

    pub fn write(&self, shortcode: &str, text: &str) -> Result<()> {
        replace(&self.path(shortcode)?, text)
    }

    pub fn delete(&self, shortcode: &str) -> Result<()> {
        let path = self.path(shortcode)?;
        match fs::remove_file(&path) {
            Ok(()) => {
                if let Some(parent) = path.parent() {
                    sync_dir(parent);
                }
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_error(&path)(e)),
        }
    }

    pub fn delete_unlisted(&self, allowlist: &[String]) -> Result<()> {
        let (Some(dir), Some(prefix)) = (self.prefix.parent(), self.prefix.file_name()) else {
            return Ok(());
        };
        let mut recorded = Vec::new();
        for entry in fs::read_dir(dir).map_err(io_error(dir))? {
            let name = entry.map_err(io_error(dir))?.file_name();
            let shortcode = name.to_str().and_then(|name| name.strip_prefix(prefix.to_str()?));
            recorded.extend(shortcode.filter(|sc| is_shortcode(sc)).map(str::to_owned));
        }
        for shortcode in unlisted(recorded, allowlist) {
            self.delete(&shortcode)?;
        }
        Ok(())
    }
}
