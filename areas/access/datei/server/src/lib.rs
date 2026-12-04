//! DaTEI's host crate: the presenter's routes over prebuilt read models, the project gate (the
//! hidden set, Unknown projects), the presenter's own SQL until DEV-7939, and the facade `Datei`
//! that `access-server` mounts (ADR-0009).

// The modules are private: a host reaches DaTEI through `Datei` and `DateiConfig` alone. The
// `testonly` variant (`datei_server_reproduction`, feature `reproduction`) opens them to the
// crate's integration tests and `tei-compare`.
#[cfg(not(feature = "reproduction"))]
mod search_service;
#[cfg(feature = "reproduction")]
pub mod search_service;
#[cfg(not(feature = "reproduction"))]
mod serve;
#[cfg(feature = "reproduction")]
pub mod serve;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use datei_ports::{ProjectNames, Shortcode};
use serve::{build_readonly_state, serve_router, ServeState};
pub use serve::{Base, BaseError};

/// What DaTEI is configured with: the base it is mounted at (`DATEI_BASE`), the directory of its
/// read models (`DATEI_READ_MODEL_DIR`, one `<SHORTCODE>.sqlite` each), and the hidden set the
/// host hands every presenting capability.
#[derive(Debug, Clone)]
pub struct DateiConfig {
    pub base: Base,
    pub read_model_dir: PathBuf,
    pub hidden: BTreeSet<Shortcode>,
}

impl DateiConfig {
    /// From `DATEI_BASE` and `DATEI_READ_MODEL_DIR`; `None` when `DATEI_BASE` is unset or empty,
    /// which leaves DaTEI unmounted.
    pub fn from_env(hidden: BTreeSet<Shortcode>) -> Result<Option<Self>, String> {
        let base = std::env::var("DATEI_BASE").unwrap_or_default();
        if base.is_empty() {
            return Ok(None);
        }
        let base: Base = base.parse().map_err(|e| format!("DATEI_BASE: {e}"))?;
        let read_model_dir = std::env::var_os("DATEI_READ_MODEL_DIR")
            .filter(|dir| !dir.is_empty())
            .ok_or("DATEI_READ_MODEL_DIR is not set")?;
        Ok(Some(Self { base, read_model_dir: PathBuf::from(read_model_dir), hidden }))
    }
}

/// DaTEI as a host mounts it: its router, nested at [`Datei::base`].
pub struct Datei {
    state: Arc<ServeState>,
}

impl Datei {
    /// Opens every read model in the configured directory and loads its project, each named
    /// through `names`. A model that cannot be served is logged and left out; its shortcode then
    /// answers as an Unknown project.
    pub async fn open(config: &DateiConfig, names: &dyn ProjectNames) -> Result<Self, String> {
        let state = build_readonly_state(&config.read_model_dir, config.base.clone(), &config.hidden, names).await?;
        tracing::info!(project_count = state.projects.len(), "DaTEI serves its read models");
        Ok(Self { state: Arc::new(state) })
    }

    /// The base the router is to be nested at.
    pub fn base(&self) -> &Base {
        self.state.base()
    }

    /// DaTEI's router, its routes without the base, ending in DaTEI's own fallback.
    pub fn router<S: Clone + Send + Sync + 'static>(&self) -> Router<S> {
        serve_router(self.state.clone())
    }
}

#[cfg(test)]
mod api_tests {
    /// The other DaTEI crates' names and the types of theirs a host must not reach through
    /// `datei-server`: the host mounts DaTEI through `Datei` and `DateiConfig`, and the port
    /// (`datei_ports`) is the one DaTEI crate it may name.
    const FORBIDDEN: [&str; 8] = [
        "datei_core",
        "datei_store",
        "datei_store_build",
        "datei_web",
        "ReadModel",
        "ReadHandle",
        "IrDb",
        "ServeState",
    ];

    /// `lib.rs` without its tests and comments.
    fn production_lines() -> Vec<&'static str> {
        let lib = include_str!("lib.rs");
        let end = lib.find("#[cfg(test)]\nmod api_tests").expect("the tests");
        lib[..end]
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//"))
            .collect()
    }

    #[test]
    fn no_pub_item_names_another_datei_crate() {
        let lines = production_lines();
        let mut public = 0;
        for line in &lines {
            let is_use = line.starts_with("use ") || line.starts_with("pub use ");
            assert!(
                !(is_use && FORBIDDEN[..4].iter().any(|name| line.contains(name))),
                "lib.rs imports another DaTEI crate, which hides its types from this test: {line}"
            );
            if line.starts_with("pub use ") {
                assert_eq!(
                    *line, "pub use serve::{Base, BaseError};",
                    "a re-export this test does not read"
                );
            }
            if line.starts_with("pub ") && !line.starts_with("pub mod ") {
                public += 1;
                let named: Vec<_> = FORBIDDEN.iter().filter(|name| line.contains(*name)).collect();
                assert!(named.is_empty(), "a pub item names {named:?}: {line}");
            }
        }
        assert!(public > 5, "the pub items were not found");
    }
}
