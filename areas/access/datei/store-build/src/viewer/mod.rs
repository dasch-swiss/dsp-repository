//! The Rebuild's steps over the renderer's reads: the slot relocation membership, and the
//! navigation preparation, which paints with `datei_core` what `datei_store` reads.

pub use datei_store::viewer::*;

pub mod nav_prepare;
#[cfg(test)]
mod render_tests;
pub mod slot_render;
