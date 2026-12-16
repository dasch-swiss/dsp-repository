//! Processing module for TEI transformations
//!
//! This module provides the IR-backed HTML emitter
//! (`dom_generator_ir::render_events_to_html`) and the CSS writer. Per
//! CLAUDE.md "the render contract", every TEI element renders as a
//! `<tei-{name}>` custom element.

pub mod css_body_validator;
pub mod css_parser;
pub mod css_root_url;
pub mod css_writer;
pub mod definition_validate;
pub mod dom_generator_ir;
pub mod dt_condition;
pub mod dt_filter;
pub mod dt_value;
pub mod entry_order;
pub mod label_generator;
pub mod link_text;
pub mod realisation;
pub mod references;
pub mod selector_match;
pub mod sort_key;
pub mod substitution;
pub mod text_from_attribute;
pub mod toggles;
pub mod whitespace;

pub use css_parser::selector_to_element_name;
pub use css_writer::{generate_css, generate_css_with_definitions, get_element_variants};
pub use selector_match::{matches, parse, NodeFacts, ParsedSelector, SelectorError};
