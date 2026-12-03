//! Project entity - the top-level container for views.
//!
//! A project groups multiple views together, allowing them to share
//! ODD and CSS files while maintaining independent TEI content and processing.
//!
//! The `Project` handle is an in-memory value built at boot from the
//! workspace registry row (id/title/description) plus the IR DB
//! (`project_meta.adopted_fonts_json` for the adopted-fonts list). There
//! is no on-disk project config file — title/description persist to the
//! registry, fonts to `project_meta`.
//!
//! ## Directory Structure
//!
//! ```text
//! project/
//! ├── .tei-ir.sqlite            # The IR — source of truth for config + fonts
//! ├── files/                    # Edition files (flat: TEI, ODD, CSS together)
//! └── views/                    # Flat layout: one directory per view
//!     └── {view-id}/
//!         └── output/           # Generated output
//! ```

use std::path::PathBuf;

/// A project is the top-level container for edition units.
///
/// Projects provide:
/// - A named container for multiple units
/// - Shared file access between units (via references)
/// - Common configuration and metadata
#[derive(Debug, Clone)]
pub struct Project {
    /// Unique identifier (derived from directory name)
    pub id: String,
    /// Human-readable project title
    pub title: String,
    /// Optional project description
    pub description: Option<String>,
    /// Root directory containing the project
    pub root: PathBuf,
    /// Catalogued font family names the project has adopted.
    /// Order is user-visible; the info page renders them in this order.
    /// The renderer emits `<link>` tags only for families in this list.
    pub fonts: Vec<String>,
}

impl Project {
    /// Get the project-level files directory path
    pub fn files_dir(&self) -> PathBuf {
        self.root.join("files")
    }
}
