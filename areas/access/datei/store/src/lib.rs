//! DaTEI's read model in SQLite, for reading: `IrDb` (opening, pragmas, the schema, and the one
//! write that finishes a built model), the read-only pool, and every read of the model. It
//! re-exports `datei_core`'s modules at the same paths beside its own; the writes are
//! `datei_store_build`'s (ADR-0009).

pub use datei_core::*;

mod handle;
pub mod ir;
pub mod processing;
pub mod viewer;

pub use handle::{ReadHandle, Reads};

pub mod css_writer {
    pub use crate::processing::css_writer::*;
}
