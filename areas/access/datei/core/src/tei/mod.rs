//! TEI-XML parsing.
//!
//! Contains the IR-load streaming parser and the element registry.

pub mod elements;
pub mod milestone_presets;
pub mod parser;

pub use elements::{get_element_def, ConversionMethod, TeiElementDef, TeiModule};
pub use milestone_presets::{milestone_kind_for_unit, milestone_propagation_preset, normalise_milestone_unit_token};
