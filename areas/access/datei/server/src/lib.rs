//! DaTEI's host crate: the activation that builds each project's read model, the follow that
//! rebuilds an announced one beside it and swaps it in, the presenter's routes over those models,
//! the project gate (the hidden set, Unknown projects, 503 until a project is ready), the
//! presenter's own SQL until DEV-7939, and the facade `Datei` that `access-server` mounts
//! (ADR-0009).

// The modules are private: a host reaches DaTEI through `Datei` and `DateiConfig` alone. The
// `testonly` variant (`datei_server_reproduction`, feature `reproduction`) opens them to the
// crate's integration tests and `tei_compare`.
#[cfg(not(feature = "reproduction"))]
mod activation;
#[cfg(feature = "reproduction")]
pub mod activation;
mod follow;
#[cfg(not(feature = "reproduction"))]
mod search_service;
#[cfg(feature = "reproduction")]
pub mod search_service;
#[cfg(not(feature = "reproduction"))]
mod serve;
#[cfg(feature = "reproduction")]
pub mod serve;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use activation::{Activation, Faults};
use axum::Router;
use datei_ports::{DateiFiles, ProjectNames, Shortcode};
use serve::{serve_router, ProjectState, ServeState};
pub use serve::{Base, BaseError};

/// What DaTEI is configured with: the base it is mounted at (`DATEI_BASE`), the directory it
/// builds its read models in (`DATEI_READ_MODEL_DIR`, one `<SHORTCODE>.<n>.sqlite` each), the
/// hidden set the host hands every presenting capability, and how long DaTEI waits before it tries
/// a failed announced project once more.
#[derive(Debug, Clone)]
pub struct DateiConfig {
    pub base: Base,
    pub read_model_dir: PathBuf,
    pub hidden: BTreeSet<Shortcode>,
    /// The host's alone to set, from the interval it gives the files port.
    pub retry_after: Duration,
}

impl DateiConfig {
    /// From `DATEI_BASE` and `DATEI_READ_MODEL_DIR`, with the `hidden` set and `retry_after` the
    /// host gives; `None` when `DATEI_BASE` is unset or empty, which leaves DaTEI unmounted.
    pub fn from_env(hidden: BTreeSet<Shortcode>, retry_after: Duration) -> Result<Option<Self>, String> {
        let base = std::env::var("DATEI_BASE").unwrap_or_default();
        if base.is_empty() {
            return Ok(None);
        }
        let base: Base = base.parse().map_err(|e| format!("DATEI_BASE: {e}"))?;
        let read_model_dir = std::env::var_os("DATEI_READ_MODEL_DIR")
            .filter(|dir| !dir.is_empty())
            .ok_or("DATEI_READ_MODEL_DIR is not set")?;
        Ok(Some(Self {
            base,
            read_model_dir: PathBuf::from(read_model_dir),
            hidden,
            retry_after,
        }))
    }
}

/// DaTEI as a host mounts it: its router, nested at [`Datei::base`], answering 503 until
/// [`Datei::activate`] has listed and built its projects.
pub struct Datei {
    state: Arc<ServeState>,
    read_model_dir: PathBuf,
    retry_after: Duration,
    activated: AtomicBool,
}

impl Datei {
    /// DaTEI before its activation. Does no I/O.
    pub fn new(config: &DateiConfig) -> Self {
        Self {
            state: Arc::new(ServeState::new(config.base.clone(), config.hidden.clone())),
            read_model_dir: config.read_model_dir.clone(),
            retry_after: config.retry_after,
            activated: AtomicBool::new(false),
        }
    }

    /// The base the router is to be nested at.
    pub fn base(&self) -> &Base {
        self.state.base()
    }

    /// DaTEI's router, its routes without the base, ending in DaTEI's own fallback.
    pub fn router<S: Clone + Send + Sync + 'static>(&self) -> Router<S> {
        serve_router(self.state.clone())
    }

    /// Subscribes to `files`' announcements, lists DaTEI's projects through it and builds each
    /// read model from empty, one at a time, naming each through `names`; a project serves once its
    /// model is built and loaded. Then follows the announcements on the same thread
    /// (`docs/src/datei/operations.md`, *Following announcements*). Blocking: the host runs it on a
    /// blocking thread of its Tokio runtime after binding its port. Returns only at the first check
    /// after `shutdown` is set, or once `files` drops its listener. Runs once per process: a second
    /// call is refused and logged.
    pub fn activate(&self, files: Arc<dyn DateiFiles>, names: Arc<dyn ProjectNames>, shutdown: Arc<AtomicBool>) {
        self.activate_with_faults(files, names, shutdown, &Faults::default());
    }

    /// [`Datei::activate`], with `faults` injected.
    #[cfg(feature = "reproduction")]
    pub fn activate_with(
        &self,
        files: Arc<dyn DateiFiles>,
        names: Arc<dyn ProjectNames>,
        shutdown: Arc<AtomicBool>,
        faults: &Faults,
    ) {
        self.activate_with_faults(files, names, shutdown, faults);
    }

    fn activate_with_faults(
        &self,
        files: Arc<dyn DateiFiles>,
        names: Arc<dyn ProjectNames>,
        shutdown: Arc<AtomicBool>,
        faults: &Faults,
    ) {
        if self.activated.swap(true, Ordering::SeqCst) {
            tracing::error!("DaTEI's activation runs once per process; a second call is refused");
            return;
        }
        // Before the listing, so a change made while start-up runs is announced.
        let (announce, announced) = mpsc::channel();
        files.subscribe(Arc::new(follow::Announcements(announce)));
        let activation = Activation {
            state: &self.state,
            dir: &self.read_model_dir,
            files: files.as_ref(),
            names: names.as_ref(),
            shutdown: &shutdown,
            faults,
            build_started: RefCell::default(),
        };
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| activation.run())) {
            let pending = self.state.pending();
            tracing::error!(
                panic = %activation::panic_message(&*payload),
                projects = ?pending.iter().map(Shortcode::as_str).collect::<Vec<_>>(),
                "DaTEI's activation panicked; its projects not yet built fail and answer 503"
            );
            for shortcode in pending {
                self.state.set(&shortcode, ProjectState::Failed);
            }
        }
        follow::run(&activation, &announced, self.retry_after);
    }
}

#[cfg(test)]
mod api_tests {
    /// The other DaTEI crates' names and the types of theirs a host must not reach through
    /// `datei-server`: the host mounts DaTEI through `Datei` and `DateiConfig`, and the port
    /// (`datei_ports`) is the one DaTEI crate it may name.
    const FORBIDDEN: [&str; 9] = [
        "datei_core",
        "datei_store",
        "datei_store_build",
        "datei_web",
        "ReadModel",
        "ReadHandle",
        "IrDb",
        "ServeState",
        "RebuildStep",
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
