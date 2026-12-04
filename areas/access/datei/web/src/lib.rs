//! DaTEI's views: the renderer (the read model to the edition's HTML) and the presenter's pages, as
//! Maud. It reads the model only through `datei_store`'s functions over a [`ReadHandle`], names no
//! database crate and no web framework; `datei-server` holds the routes (ADR-0009). It re-exports
//! `datei_store`'s modules at the same paths beside its own.

pub use datei_store::*;

pub mod presenter;
pub mod viewer;
