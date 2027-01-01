use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use shared_stand_in::{entry_kind, generation_dir, EntryKind, Generation, FILE_MANIFEST, SNAPSHOT_FILE};

use crate::Subtrees;

const BUFFER: usize = 64 * 1024;

impl Subtrees {
    /// Whether `generation` is exactly this output; anything missing, unreadable or linked is not.
    #[must_use]
    pub fn holds_output(
        &self,
        shortcode: &str,
        generation: &Generation,
        snapshot: &mut dyn Read,
        manifest: Option<&[u8]>,
    ) -> bool {
        let [Some(sync), Some(media)] = self.roots().map(|root| generation_dir(root, shortcode, generation)) else {
            return false;
        };
        let is_directory = |path: &Path| entry_kind(path).is_ok_and(|kind| kind == EntryKind::Directory);
        if !(is_directory(&sync) && is_directory(&media)) {
            return false;
        }
        let media_manifest = media.join(FILE_MANIFEST);
        let same_manifest = match manifest {
            Some(mut manifest) => holds(&media_manifest, &mut manifest),
            None => entry_kind(&media_manifest).is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
        };
        same_manifest && holds(&sync.join(SNAPSHOT_FILE), snapshot)
    }
}

fn holds(path: &Path, content: &mut dyn Read) -> bool {
    entry_kind(path).is_ok_and(|kind| kind == EntryKind::File)
        && File::open(path).and_then(|file| same_bytes(file, content)).unwrap_or(false)
}

fn same_bytes(a: impl Read, b: impl Read) -> io::Result<bool> {
    let (mut a, mut b) = (BufReader::with_capacity(BUFFER, a), BufReader::with_capacity(BUFFER, b));
    loop {
        let (left, right) = (a.fill_buf()?, b.fill_buf()?);
        let n = left.len().min(right.len());
        if n == 0 {
            return Ok(left.len() == right.len());
        }
        if left[..n] != right[..n] {
            return Ok(false);
        }
        a.consume(n);
        b.consume(n);
    }
}
