//! DaTEI's engine core: the configuration, the TEI and ODD models, text processing, search strings,
//! the chrome contract and theme, and the read model's types. No database, no Maud, no web
//! framework, no filesystem (ADR-0009): it reads a project's files only through
//! `datei_ports::FileSource`, and `datei-store` and `datei-store-build` hold everything that runs
//! SQL.

pub mod chrome_contract;
pub mod chrome_theme;
pub mod config;
pub mod core;
pub mod files;
pub mod ir;
pub mod odd;
pub mod output;
pub mod prefix;
pub mod processing;
pub mod tei;
pub mod viewer;

pub use core::{
    Behaviour, ConfigError, EditionError, ElementSpec, Model, OddParseError, ProcessingModel, PubUnitError,
    StorageError, TeiParseError, TeiProtoError, ViewError,
};

pub use config::{
    BehaviourConfig, ChoiceConfig, ChoiceDisplay, DisplayUnit, DisplayUnitConfig, DividerPosition, ElementConfig,
    FileSplitConfig, GranularityConfig, GranularityMode, ListStyle, Project,
};
pub use odd::{
    build_class_to_element_map, collect_odd_classes, extract_matching_classes, extract_matching_classes_with_map,
    load_odd_models, merge_models, parse_odd, resolve_odd_chain, resolve_odd_chain_logged, OddSkip, OddWarning,
};
pub use output::{generate_dasch_theme_css, generate_structural_default_css};
pub use tei::{get_element_def, ConversionMethod, TeiElementDef, TeiModule};

pub mod css_writer {
    pub use crate::processing::css_writer::*;
}
