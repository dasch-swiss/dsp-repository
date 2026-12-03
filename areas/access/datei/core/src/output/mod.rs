//! Output generation for HTML and CSS
//!
//! Contains default CSS definitions, the render-time available-fonts
//! catalog, the bundled fonts and the CSS font-family scanner used by
//! the preview handlers.

pub mod available_fonts_catalog;
pub mod bundled_fonts;
pub mod css_font_scan;
pub mod default_css;
pub mod svg_sanitise;

pub use default_css::{generate_dasch_theme_css, generate_structural_default_css};
