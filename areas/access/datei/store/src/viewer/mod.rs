//! The renderer's reads: the events a node renders, the milestones stamped on them, the entity
//! links, relation facts, slot roots and reference filters, and what a DaTEI Table painting reads
//! (`table_reads`). The rendering itself is `datei-web`'s; the table painting is `datei_core`'s.

pub use datei_core::viewer::*;

pub mod driven_reads;
pub mod entity_links;
pub mod milestone_stamp;
pub mod relation_facts;
pub mod render;
pub mod render_chunk;
pub mod slot_render;
pub mod table_reads;
