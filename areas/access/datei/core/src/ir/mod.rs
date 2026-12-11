//! The read model's types and the parts of its logic that run no SQL: search strings and profiles,
//! durable ids, selector tokens, content models. `datei-store` re-exports these modules at the same
//! paths beside its own.

pub mod container;
pub mod content_model;
pub mod cross_view;
pub mod declaration_context;
pub mod driven_grid;
pub mod driving_file;
pub mod dt_file_selection;
pub mod dt_tables;
pub mod durable_id;
pub mod error;
pub mod fields;
pub mod fields_index;
pub mod fingerprint_encoder;
pub mod image_map;
pub mod image_query;
pub mod image_table;
pub mod nav_prepared;
pub mod page_setup;
pub mod prefixdef;
pub mod search_dimensions;
pub mod search_index;
pub mod search_profile;
pub mod search_query;
pub mod search_result_sets;
pub mod search_strings;
pub mod selector_tokens;
pub mod text_collapse;
pub mod types;
pub mod view_config;
pub mod view_edited_styles;
pub mod view_files;
pub mod view_spec;

pub use error::CoreError;
pub use types::{
    AttrRow, AttrsByNode, ContentModel, DtTable, DtTableId, EdgeRow, GridItemId, LoadStats, NodeId, NodeKind, NodeRow,
    PageSetupGrid, PageSetupGridItem, PageSetupSlot, PointerConfig, Position, ProjectId, RenderEvent, ResolveStats,
    RouteChunk, SlotId, SlotKind, SlotPickerAttribute, SlotPickerAttributeOp, SourceFileId, SourceFileRow,
    SpacingOverride, SplitRule, UnreachedEntries, UnresolvedRefDiagnostic, ViewId, ViewerInitial, WhitespaceConfig,
};
pub use view_spec::{CssSelection, SourceFileRef, ViewSpec};
