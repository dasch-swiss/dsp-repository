//! Read models for `datei-server`'s tests: a project rebuilt with `datei-store-build` and finished
//! into `<dir>/<SHORTCODE>.sqlite`, the layout the server reads, and a name port.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use datei_ports::{ProjectNames, Shortcode};
use datei_store_build::files::ProjectFiles;
use datei_store_build::ir::config_doc::{ConfigDoc, ConfigEntryDoc};
use datei_store_build::ir::IrDb;

/// Builds the model of `files` under `doc` into `<dir>/<shortcode>.sqlite`, finished as the
/// server reads it; returns its path.
pub fn build_model(dir: &Path, shortcode: &str, files: &ProjectFiles, doc: &ConfigDoc) -> PathBuf {
    let path = dir.join(format!("{shortcode}.sqlite"));
    let mut db = IrDb::open(&path).expect("open the model");
    datei_store_build::rebuild::rebuild(&mut db, files, doc, |_| {}).expect("rebuild");
    db.finish().expect("finish the model");
    path
}

/// `doc` with every view published, for the server to serve. A published
/// view's navigation is prepared by the Rebuild, which needs its chunking: a view without one
/// is split.
pub fn publish_all(mut doc: ConfigDoc) -> ConfigDoc {
    for view in &mut doc.views {
        view.config.retain(|e| e.key != "view.published");
        view.config
            .push(ConfigEntryDoc { key: "view.published".into(), value: "true".into() });
        if !view.config.iter().any(|e| e.key == "view.chunking") {
            view.config
                .push(ConfigEntryDoc { key: "view.chunking".into(), value: "split".into() });
        }
    }
    doc
}

/// The reproduction fixture, every view published, built as `<dir>/<shortcode>.sqlite`.
pub fn fixture_model(dir: &Path, shortcode: &str) -> PathBuf {
    let (files, doc) = datei_store_build_testing::fixture();
    build_model(dir, shortcode, &files, &publish_all(doc))
}

/// A name port answering from a map: a project without an entry has no name.
#[derive(Default)]
pub struct Names(pub HashMap<Shortcode, String>);

impl Names {
    pub fn with(shortcode: &str, name: &str) -> Self {
        Self(HashMap::from([(shortcode.parse().expect("a Shortcode"), name.to_string())]))
    }
}

impl ProjectNames for Names {
    fn name(&self, shortcode: &Shortcode) -> Option<String> {
        self.0.get(shortcode).cloned()
    }
}

/// The Shortcode `text`.
pub fn shortcode(text: &str) -> Shortcode {
    text.parse().expect("a Shortcode")
}
