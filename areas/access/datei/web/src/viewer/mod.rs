//! The renderer: the one place the read model becomes the edition's HTML. It reads through
//! `datei_store`'s functions over a [`crate::ReadHandle`]; the reads a rendering makes, and the
//! DaTEI Table painting, are `datei_store`'s and `datei_core`'s, re-exported here at their paths.

pub use datei_store::viewer::*;

pub mod back_links;
pub mod carried_query;
pub mod column_control;
pub mod destinations;
pub mod driven_printer;
pub mod dt_printer;
mod element_images;
pub mod focus;
pub mod fonts_head;
pub mod hidden;
pub mod highlight;
pub mod iiif_image_viewer;
pub mod link_report;
pub mod reference_links;
pub mod render_chunk;
pub mod slot_toggles;
pub mod toc_filter;
pub mod toggle_controls;

pub use dt_printer::RequestParams;
pub use fonts_head::render_font_head;
pub use highlight::{HighlightSpec, HIGHLIGHT_CLASS};
pub use render_chunk::{
    render_html_for_chunk, render_html_for_chunk_with_links, render_html_for_chunk_with_variants, render_panel_table,
    render_preview_fragment, reopened_chain, PanelTable,
};
