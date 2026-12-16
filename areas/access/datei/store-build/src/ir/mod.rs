pub use datei_store::ir::*;

pub mod cancel;
pub mod chunk_labels;
pub mod chunk_orders;
pub mod config_doc;
pub mod convert_config;
pub mod cross_view;
pub mod db;
pub mod driven_grid;
pub mod driven_grid_read;
pub mod driving_file;
pub mod driving_file_resolve;
pub mod dt_tables;
pub mod edited_css_seed;
pub mod fields_index;
pub mod header;
pub mod image_map;
pub mod image_resolve;
pub mod image_viewer;
pub mod lifecycle;
pub mod load;
pub mod materialise;
pub mod nav_prepared;
pub mod node_marker_classes;
pub mod output;
pub mod page_setup;
pub mod presence;
pub mod query;
pub mod registers;
pub mod resolve;
pub mod route;
pub mod search_index;
pub mod search_query;
pub mod spacing;
pub mod toc;
pub mod ui_labels;
pub mod unit_transfer;
pub mod view_config;
pub mod view_edited_styles;
pub mod view_files;

pub use db::IrDbWrites;
pub use lifecycle::{IrDbLifecycle, LifecycleTx};

/// The extension traits that carry `IrDb`'s writes, for `use crate::ir::writes::*`.
pub mod writes {
    pub use super::db::IrDbWrites;
    pub use super::lifecycle::IrDbLifecycle;
    pub use super::load::IrDbLoad;
    pub use super::resolve::IrDbResolve;
    pub use super::route::IrDbRoute;
}
