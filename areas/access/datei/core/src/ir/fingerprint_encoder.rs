//! The canonical encoding the fingerprints of the derived indexes hash:
//! integers as fixed-width little-endian, strings and lists prefixed by
//! their length, an optional string by a presence byte. Equal inputs
//! written in the same order give equal bytes.

use sha2::{Digest, Sha256};

/// The canonical encoder, hashing as it writes.
#[derive(Default)]
pub struct Encoder(Sha256);

impl Encoder {
    pub fn new() -> Self {
        Encoder(Sha256::new())
    }

    pub fn int(&mut self, v: i64) {
        self.0.update(v.to_le_bytes());
    }

    pub fn str(&mut self, s: &str) {
        self.0.update((s.len() as u64).to_le_bytes());
        self.0.update(s.as_bytes());
    }

    pub fn list(&mut self, len: usize) {
        self.0.update((len as u64).to_le_bytes());
    }

    pub fn strs(&mut self, items: &[String]) {
        self.list(items.len());
        for s in items {
            self.str(s);
        }
    }

    pub fn opt_str(&mut self, s: Option<&str>) {
        match s {
            None => self.0.update([0]),
            Some(s) => {
                self.0.update([1]);
                self.str(s);
            }
        }
    }

    /// The hex digest.
    pub fn finish(self) -> String {
        self.0.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}
