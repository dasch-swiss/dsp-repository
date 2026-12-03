//! DaTEI's Rebuild: the writes over `datei_store::ir::IrDb` that build a read model from a
//! project's files and its configuration document. It re-exports `datei_store`'s modules at the
//! same paths beside its own (ADR-0009).

pub use datei_store::*;

pub mod ir;
pub mod pipeline;
pub mod processing;
pub mod rebuild;
pub mod viewer;
