//! DaTEI's activation: projects listed by the port, built one at a time into the read-model
//! directory, each answering 503 until ready and failing alone; the directory's start-up cleanup,
//! the Rebuild marker, cancellation and the gate's 503 before discovery; and the follow: an
//! announced project rebuilt in place, added or withdrawn.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use axum::Router;
use datei_core_testing::ProjectBuilder;
use datei_ports::{ChangeListener, DateiFiles, FileSource, LogicalPath, PortError, ProjectNames, Shortcode};
use datei_ports_fake::{FakeDateiFiles, FakeFile, FakeProject, FakeProjectNames, Unannounced};
use datei_server::activation::Faults;
use datei_server::{Datei, DateiConfig};
use datei_server_testing::{publish_all, shortcode};
use datei_store_build::ir::config_doc::ConfigEntryDoc;
use datei_store_build::rebuild::RebuildStep;
use datei_store_build_testing::{builder_where, config};
use tracing_test::traced_test;

use crate::support::get;

const META: &str = r#"<meta name="robots" content="noindex, nofollow">"#;

/// The fixture's configuration, every view published, `main` with a unit filter.
fn configuration() -> String {
    let mut doc = publish_all(config());
    let main = doc.views.iter_mut().find(|v| v.name == "main").expect("the view main");
    main.config
        .push(ConfigEntryDoc { key: "view.unit_select_label".into(), value: "Unit".into() });
    toml::to_string(&doc).expect("the configuration serialises")
}

/// The fixture as one generation holds it, with `configuration` as its `datei.toml`.
fn project_with(configuration: impl Into<Vec<u8>>) -> FakeProject {
    let mut builder: ProjectBuilder = builder_where(|_| true);
    builder.configuration(configuration);
    builder.build()
}

fn fixture_project() -> FakeProject {
    project_with(configuration())
}

/// A port holding `projects`.
fn port(projects: Vec<(&str, FakeProject)>) -> Arc<FakeDateiFiles> {
    let files = FakeDateiFiles::new();
    for (sc, project) in projects {
        files.put(shortcode(sc), project);
    }
    Arc::new(files)
}

fn datei(dir: &Path, hidden: &[&str]) -> Arc<Datei> {
    datei_retrying_after(dir, hidden, Duration::from_secs(3600))
}

fn datei_retrying_after(dir: &Path, hidden: &[&str], retry_after: Duration) -> Arc<Datei> {
    Arc::new(Datei::new(&DateiConfig {
        base: "/datei".parse().unwrap(),
        read_model_dir: dir.to_path_buf(),
        hidden: hidden.iter().map(|sc| shortcode(sc)).collect(),
        retry_after,
    }))
}

fn router(datei: &Datei) -> Router {
    Router::new().nest("/datei", datei.router())
}

/// Runs the activation's start-up on a blocking thread, as a host does, inside the test's span so
/// that its logs are the test's. The port announces nothing, so the activation returns once
/// start-up is done.
async fn activate_with(
    datei: &Arc<Datei>,
    files: Arc<dyn DateiFiles>,
    names: Arc<dyn ProjectNames>,
    shutdown: Arc<AtomicBool>,
    faults: Faults,
) {
    let (datei, span) = (datei.clone(), tracing::Span::current());
    let files: Arc<dyn DateiFiles> = Arc::new(Unannounced(files));
    tokio::task::spawn_blocking(move || {
        let _entered = span.enter();
        datei.activate_with(files, names, shutdown, &faults);
    })
    .await
    .expect("the activation returns");
}

/// Runs the whole activation, start-up and follow, on a blocking thread inside the test's span;
/// it returns once `shutdown` is set, which dropping the result does too, so a failing test ends
/// instead of the runtime waiting for the follow.
fn following(datei: &Arc<Datei>, files: Arc<dyn DateiFiles>, shutdown: &Arc<AtomicBool>) -> Following {
    let (datei, span, flag) = (datei.clone(), tracing::Span::current(), shutdown.clone());
    let activation = tokio::task::spawn_blocking(move || {
        let _entered = span.enter();
        datei.activate(files, no_names(), flag);
    });
    Following { activation: Some(activation), shutdown: shutdown.clone() }
}

struct Following {
    activation: Option<tokio::task::JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
}

impl Drop for Following {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

/// Sets the shutdown flag and waits for the activation to return.
async fn stop(mut following: Following) {
    following.shutdown.store(true, Ordering::SeqCst);
    let activation = following.activation.take().expect("the activation");
    tokio::time::timeout(Duration::from_secs(60), activation)
        .await
        .expect("the activation returns after the shutdown")
        .expect("the activation does not panic");
}

async fn activate(datei: &Arc<Datei>, files: Arc<dyn DateiFiles>) {
    activate_with(datei, files, no_names(), no_shutdown(), Faults::default()).await;
}

fn no_names() -> Arc<dyn ProjectNames> {
    Arc::new(FakeProjectNames::new())
}

fn no_shutdown() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

/// The names of the files and directories in `dir`, sorted, each model's build number written
/// as `N` (`0001.N.sqlite`): the number counts the builds of the test process.
fn listing(dir: &Path) -> Vec<String> {
    let numbered = regex::Regex::new(r"^([0-9A-F]{4})\.[0-9]+\.sqlite").unwrap();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            numbered.replace(&name, "$1.N.sqlite").into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The path of the one model of `sc` in `dir`.
fn model_of(dir: &Path, sc: &str) -> PathBuf {
    let numbered = regex::Regex::new(&format!(r"^{sc}\.[0-9]+\.sqlite$")).unwrap();
    let mut models = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|path| numbered.is_match(path.file_name().unwrap().to_str().unwrap()));
    let model = models.next().expect("a model");
    assert!(models.next().is_none(), "one model of {sc}");
    model
}

async fn status(router: &Router, uri: &str) -> u16 {
    get(router, uri).await.0
}

/// Asserts `uri` answers 503 with `Retry-After` and `no-store`, and returns whether it carried
/// `X-Robots-Tag`.
async fn assert_unavailable(router: &Router, uri: &str) -> bool {
    let (status, headers, _) = get(router, uri).await;
    assert_eq!(status, 503, "{uri}");
    assert_eq!(headers["retry-after"], "30", "{uri}");
    assert_eq!(headers["cache-control"], "no-store", "{uri}");
    headers.contains_key("x-robots-tag")
}

/// A port over a fake whose sources call `hook` before every file they read and count their
/// configuration reads, whose `projects()` may be replaced by an answer of its own or fail a
/// number of times, and which answers `project()` for the shortcodes in `unavailable` with
/// [`PortError::Unavailable`]. Its fake's announcements reach the listeners it is subscribed.
struct HookedPort {
    inner: Arc<FakeDateiFiles>,
    hook: Arc<dyn Fn(&Shortcode) + Send + Sync>,
    listing: Option<Result<Vec<Shortcode>, ()>>,
    /// The next this many `projects()` fail.
    listing_failures: AtomicU32,
    /// Called before `projects()` answers.
    before_listing: Option<Box<dyn Fn() + Send + Sync>>,
    unavailable: Mutex<BTreeSet<Shortcode>>,
    configuration_reads: Arc<Mutex<BTreeMap<Shortcode, usize>>>,
}

impl HookedPort {
    fn new(inner: Arc<FakeDateiFiles>, hook: impl Fn(&Shortcode) + Send + Sync + 'static) -> Self {
        Self {
            inner,
            hook: Arc::new(hook),
            listing: None,
            listing_failures: AtomicU32::new(0),
            before_listing: None,
            unavailable: Mutex::default(),
            configuration_reads: Arc::default(),
        }
    }

    /// How often a source of `sc` has read its configuration.
    fn configuration_reads(&self, sc: &str) -> usize {
        self.configuration_reads
            .lock()
            .unwrap()
            .get(&shortcode(sc))
            .copied()
            .unwrap_or(0)
    }
}

impl DateiFiles for HookedPort {
    fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
        if let Some(before) = &self.before_listing {
            before();
        }
        let away = || PortError::unavailable(None, std::io::Error::other("the bucket is away"));
        if self
            .listing_failures
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(away());
        }
        match &self.listing {
            None => self.inner.projects(),
            Some(Ok(listed)) => Ok(listed.clone()),
            Some(Err(())) => Err(away()),
        }
    }

    fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
        if self.unavailable.lock().unwrap().contains(shortcode) {
            return Err(PortError::unavailable(None, std::io::Error::other("the token is mid-write")));
        }
        let inner = self.inner.project(shortcode)?;
        Ok(Box::new(HookedSource {
            shortcode: shortcode.clone(),
            inner,
            hook: self.hook.clone(),
            configuration_reads: self.configuration_reads.clone(),
        }))
    }

    fn subscribe(&self, listener: Arc<dyn ChangeListener>) {
        self.inner.subscribe(listener);
    }
}

struct HookedSource {
    shortcode: Shortcode,
    inner: Box<dyn FileSource>,
    hook: Arc<dyn Fn(&Shortcode) + Send + Sync>,
    configuration_reads: Arc<Mutex<BTreeMap<Shortcode, usize>>>,
}

impl FileSource for HookedSource {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        self.inner.layout()
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
        *self
            .configuration_reads
            .lock()
            .unwrap()
            .entry(self.shortcode.clone())
            .or_default() += 1;
        self.inner.configuration()
    }

    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
        (self.hook)(&self.shortcode);
        self.inner.file(path)
    }
}

/// A gate a build waits at until the test opens it.
#[derive(Default)]
struct Latch {
    open: Mutex<bool>,
    opened: Condvar,
}

impl Latch {
    /// Waits until released, or a minute, so that a failing test ends instead of hanging.
    fn wait(&self) {
        let open = self.open.lock().unwrap();
        let _ = self
            .opened
            .wait_timeout_while(open, Duration::from_secs(60), |open| !*open)
            .unwrap();
    }

    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

/// Polls `check` every 100 ms until it holds, for up to a minute; `what` names it if it never does.
async fn until<F: std::future::Future<Output = bool>>(what: &str, check: impl Fn() -> F) {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} never happened");
}

/// Polls `uri` until it answers `want`.
async fn until_status(router: &Router, uri: &str, want: u16) {
    until(&format!("{uri} answers {want}"), || async { status(router, uri).await == want }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn before_discovery_every_route_answers_503_and_after_it_an_unlisted_shortcode_404() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &["0001"]);
    let router = router(&datei);
    for uri in [
        "/datei",
        "/datei/0001",
        "/datei/0001/main/chunk/0",
        "/datei/0001/theme.css",
        "/datei/_static/style.css",
        "/datei/nope/a/b",
    ] {
        assert!(
            !assert_unavailable(&router, uri).await,
            "{uri}: no robots header before discovery"
        );
    }
    activate(&datei, port(vec![])).await;
    let (status, headers, _) = get(&router, "/datei/0001").await;
    assert_eq!(status, 404);
    assert_eq!(headers["cache-control"], "no-store");
    assert!(!headers.contains_key("x-robots-tag"));
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_background_build_the_project_serves_its_search_index_units_theme_and_name() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let names: Arc<dyn ProjectNames> = Arc::new(FakeProjectNames::new().with(shortcode("0001"), "Gottfried Keller"));
    activate_with(
        &datei,
        port(vec![("0001", fixture_project())]),
        names,
        no_shutdown(),
        Faults::default(),
    )
    .await;
    let router = router(&datei);
    for uri in [
        "/datei/0001/search?q=Hello",
        "/datei/0001/main/units?q=",
        "/datei/0001/theme.css",
    ] {
        assert_eq!(status(&router, uri).await, 200, "{uri}");
    }
    let page = String::from_utf8(get(&router, "/datei/0001/main/chunk/0").await.2).unwrap();
    assert!(page.contains("Gottfried Keller"), "the page names the project");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_successful_build_the_directory_holds_only_the_model_and_serving_adds_no_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    activate(&datei, port(vec![("0001", fixture_project())])).await;
    assert_eq!(listing(dir.path()), ["0001.N.sqlite"]);
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001/main/chunk/0").await, 200);
    assert_eq!(status(&router, "/datei/0001/search?q=Hello").await, 200);
    assert_eq!(listing(dir.path()), ["0001.N.sqlite"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_whose_build_panics_fails_alone_leaving_no_marker_and_no_build_files() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let broken = fixture_project().with_answer(&LogicalPath::new("b/two.xml").unwrap(), FakeFile::Panic);
    activate(&datei, port(vec![("0001", fixture_project()), ("0002", broken)])).await;
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001/main/chunk/0").await, 200);
    assert_unavailable(&router, "/datei/0002/main/chunk/0").await;
    assert_eq!(listing(dir.path()), ["0001.N.sqlite"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn while_one_project_builds_an_already_ready_project_serves() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &["0002"]);
    let latch = Arc::new(Latch::default());
    let waiting = latch.clone();
    let files = HookedPort::new(
        port(vec![("0001", fixture_project()), ("0002", fixture_project())]),
        move |sc| {
            if sc.as_str() == "0002" {
                waiting.wait();
            }
        },
    );
    let activation = {
        let datei = datei.clone();
        tokio::spawn(async move { activate(&datei, Arc::new(files)).await })
    };
    let router = router(&datei);
    until_status(&router, "/datei/0001/main/chunk/0", 200).await;
    assert!(
        assert_unavailable(&router, "/datei/0002/main/chunk/0").await,
        "a hidden pending project carries the robots header"
    );
    latch.release();
    activation.await.unwrap();
    assert_eq!(status(&router, "/datei/0002/main/chunk/0").await, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_reads_every_file_from_the_generation_its_source_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let css = LogicalPath::new("style.css").unwrap();
    let replaced = AtomicBool::new(false);
    let replacing = fake.clone();
    let replacement_css = css.clone();
    let files = HookedPort::new(fake.clone(), move |sc| {
        if !replaced.swap(true, Ordering::SeqCst) {
            replacing.put(
                sc.clone(),
                fixture_project().with_file(&replacement_css, "p { margin: 9em; }\n"),
            );
        }
    });
    activate(&datei, Arc::new(files)).await;
    let now = fake.project(&shortcode("0001")).unwrap().file(&css).unwrap();
    assert_eq!(now, b"p { margin: 9em; }\n", "the port serves the replacement");
    let conn = rusqlite::Connection::open(model_of(dir.path(), "0001")).unwrap();
    let stored: String = conn
        .query_row(
            "SELECT content_hash FROM source_files WHERE original_path = 'style.css'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let pinned = datei_store_build::files::ContentHash::of(b"p { margin: 0; }\n").to_string();
    assert_eq!(stored, pinned, "the model holds the pinned generation's file");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_missing_when_its_pool_opens_makes_its_project_answer_503() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let faults = Faults { lose_model_before_load: true, ..Faults::default() };
    activate_with(
        &datei,
        port(vec![("0001", fixture_project())]),
        no_names(),
        no_shutdown(),
        faults,
    )
    .await;
    let router = router(&datei);
    assert_unavailable(&router, "/datei/0001").await;
    assert_eq!(
        listing(dir.path()),
        Vec::<String>::new(),
        "no database was created in its place"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn start_up_removes_planted_models_of_either_name_building_files_and_sidecars_and_keeps_anything_else() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "0001.sqlite",
        "0001.sqlite-wal",
        "0002.building.sqlite",
        "0002.building.sqlite-shm",
        "0003.sqlite-journal",
        "0007.3.sqlite",
        "0007.3.sqlite-wal",
        "0008..sqlite",
        "notes.txt",
        "083c.sqlite",
        "0004.rebuilding.tmp",
    ] {
        std::fs::write(dir.path().join(name), "planted").unwrap();
    }
    std::fs::create_dir(dir.path().join("0005.sqlite")).unwrap();
    std::fs::write(dir.path().join("0005.sqlite").join("inside"), "kept").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target.sqlite");
    std::fs::write(&target, "kept").unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join("0006.sqlite")).unwrap();
    activate(&datei(dir.path(), &[]), port(vec![])).await;
    assert_eq!(
        listing(dir.path()),
        [
            "0004.rebuilding.tmp",
            "0005.sqlite",
            "0006.sqlite",
            "0008..sqlite",
            "083c.sqlite",
            "notes.txt"
        ]
    );
    assert!(dir.path().join("0005.sqlite").join("inside").exists());
    assert!(target.exists(), "a symlink's target is never touched");
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn one_interrupted_build_is_retried_and_two_fail_the_project_without_building_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("0001.rebuilding"), "attempts=1\nstarted=1700000000\n").unwrap();
    std::fs::write(dir.path().join("0002.rebuilding"), "attempts=2\nstarted=1700000000\n").unwrap();
    let datei = datei(dir.path(), &[]);
    activate(&datei, port(vec![("0001", fixture_project()), ("0002", fixture_project())])).await;
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001").await, 200);
    assert_unavailable(&router, "/datei/0002").await;
    assert_eq!(listing(dir.path()), ["0001.N.sqlite", "0002.rebuilding"]);
    assert!(logs_contain("project_id=0002"));
    assert!(logs_contain("1700000000"), "the log names when the interrupted build started");
    assert!(logs_contain("until its marker is deleted"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_cancelled_by_the_shutdown_leaves_no_marker_and_no_build_files_and_builds_next_time() {
    let dir = tempfile::tempdir().unwrap();
    let fake = port(vec![("0001", fixture_project())]);
    let shutdown = no_shutdown();
    let stopping = shutdown.clone();
    let files = HookedPort::new(fake.clone(), move |_| stopping.store(true, Ordering::SeqCst));
    let first = datei(dir.path(), &[]);
    activate_with(&first, Arc::new(files), no_names(), shutdown, Faults::default()).await;
    assert_eq!(listing(dir.path()), Vec::<String>::new());
    assert_unavailable(&router(&first), "/datei/0001").await;

    let next = datei(dir.path(), &[]);
    activate(&next, fake).await;
    assert_eq!(status(&router(&next), "/datei/0001").await, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_injected_write_failure_leaves_no_files_and_no_marker_and_a_failed_project() {
    for at in [RebuildStep::LoadEditions, RebuildStep::BuildIndexes] {
        let dir = tempfile::tempdir().unwrap();
        let datei = datei(dir.path(), &[]);
        let faults = Faults { fail_writes_at: Some(at), ..Faults::default() };
        activate_with(
            &datei,
            port(vec![("0001", fixture_project())]),
            no_names(),
            no_shutdown(),
            faults,
        )
        .await;
        assert_eq!(listing(dir.path()), Vec::<String>::new(), "{at}");
        assert_unavailable(&router(&datei), "/datei/0001").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_project_carries_the_robots_header_when_failed_and_when_ready() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &["0001", "0002"]);
    let broken = fixture_project().with_answer(&LogicalPath::new("a/one.xml").unwrap(), FakeFile::Panic);
    activate(&datei, port(vec![("0001", fixture_project()), ("0002", broken)])).await;
    let router = router(&datei);
    let (status, headers, body) = get(&router, "/datei/0001/main/chunk/0").await;
    assert_eq!(status, 200);
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    assert!(String::from_utf8(body).unwrap().contains(META));
    for uri in ["/datei/0002", "/datei/0002/theme.css", "/datei/0002/a/b/c"] {
        assert!(assert_unavailable(&router, uri).await, "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_read_model_directory_is_created() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("models").join("datei");
    let datei = datei(&dir, &[]);
    activate(&datei, port(vec![("0001", fixture_project())])).await;
    assert_eq!(listing(&dir), ["0001.N.sqlite"]);
    assert_eq!(status(&router(&datei), "/datei/0001").await, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_model_directory_that_cannot_be_created_keeps_every_route_at_503() {
    let parent = tempfile::tempdir().unwrap();
    let file = parent.path().join("a-file");
    std::fs::write(&file, "not a directory").unwrap();
    let datei = datei(&file.join("datei"), &[]);
    activate(&datei, port(vec![("0001", fixture_project())])).await;
    let router = router(&datei);
    for uri in ["/datei/0001", "/datei/ffff", "/datei/_static/style.css"] {
        assert_unavailable(&router, uri).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_that_cannot_list_projects_keeps_every_route_at_503() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let mut files = HookedPort::new(port(vec![("0001", fixture_project())]), |_| {});
    files.listing = Some(Err(()));
    activate(&datei, Arc::new(files)).await;
    let router = router(&datei);
    for uri in ["/datei/0001", "/datei/ffff"] {
        assert_unavailable(&router, uri).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn a_second_activation_is_refused_and_logged() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    activate(&datei, port(vec![("0001", fixture_project())])).await;
    activate(&datei, port(vec![("0002", fixture_project())])).await;
    assert!(logs_contain("a second call is refused"));
    assert_eq!(listing(dir.path()), ["0001.N.sqlite"]);
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn each_broken_configuration_and_an_unknown_project_fail_that_project_alone() {
    let doc = |edit: &dyn Fn(&mut toml::Table)| {
        let mut table: toml::Table = toml::from_str(&configuration()).unwrap();
        edit(&mut table);
        toml::to_string(&table).unwrap()
    };
    let meta = |key: &'static str, value: toml::Value| {
        doc(&move |t: &mut toml::Table| {
            t["meta"].as_table_mut().unwrap().insert(key.into(), value.clone());
        })
    };
    let older = meta("config_format_version", toml::Value::Integer(11));
    let other = meta("shortcode", toml::Value::String("0FFF".into()));
    let fake = port(vec![
        ("0001", fixture_project()),
        ("0002", project_with(vec![0xff, 0xfe, 0x00])),
        ("0003", project_with("this is = not [ toml")),
        ("0004", project_with(older)),
        ("0005", project_with(other)),
        (
            "0006",
            builder_where(|_| true)
                .build()
                .with_configuration_answer(FakeFile::Unavailable("gone".into())),
        ),
    ]);
    let mut files = HookedPort::new(fake.clone(), |_| {});
    let mut listed = fake.projects().unwrap();
    // Listed, but `project()` answers `UnknownProject`.
    listed.push(shortcode("0007"));
    files.listing = Some(Ok(listed));
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    activate(&datei, Arc::new(files)).await;
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001").await, 200);
    for sc in ["0002", "0003", "0004", "0005", "0006", "0007"] {
        assert_unavailable(&router, &format!("/datei/{sc}")).await;
    }
    assert!(logs_contain(
        "datei.toml could not be read: the project's files could not be read: gone"
    ));
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn a_configuration_the_source_does_not_find_fails_the_project_alone() {
    let fake = port(vec![("0001", fixture_project())]);
    // Listed, but its source holds no `datei.toml`: a new generation without one.
    fake.put(shortcode("0002"), FakeProject::new().with_layout("<x/>"));
    let mut files = HookedPort::new(fake, |_| {});
    files.listing = Some(Ok(vec![shortcode("0001"), shortcode("0002")]));
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    activate(&datei, Arc::new(files)).await;
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001").await, 200);
    assert_unavailable(&router, "/datei/0002").await;
    assert!(logs_contain("datei.toml could not be read: the project's document is missing"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_listed_project_whose_file_layout_is_not_found_fails_alone() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let without_layout = FakeProject::new().with_configuration(configuration());
    activate(&datei, port(vec![("0001", fixture_project()), ("0002", without_layout)])).await;
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001").await, 200);
    assert_unavailable(&router, "/datei/0002").await;
    assert_eq!(listing(dir.path()), ["0001.N.sqlite"]);
}

/// The golden crawl's configuration: a theme with tokens, the bundled Jost and a logo.
fn themed() -> String {
    std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/datei.toml")).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_built_with_a_theme_serves_its_stylesheet_logo_and_font() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    activate(&datei, port(vec![("0001", project_with(themed()))])).await;
    let router = router(&datei);
    let page = String::from_utf8(get(&router, "/datei/0001/main/chunk/0").await.2).unwrap();
    let font = regex::Regex::new(r#"href="(/datei/_static/fonts/[^"]+\.css)""#).unwrap();
    let font = &font.captures(&page).expect("the page links the theme's font")[1];
    assert_eq!(status(&router, font).await, 200, "{font}");
    let theme = regex::Regex::new(r#"href="(/datei/0001/theme\.css\?v=[0-9a-f]+)""#).unwrap();
    let theme = &theme.captures(&page).expect("the page links theme.css")[1];
    let (status, headers, css) = get(&router, theme).await;
    assert_eq!(status, 200);
    assert!(headers["cache-control"].to_str().unwrap().contains("immutable"));
    assert!(
        String::from_utf8(css).unwrap().contains("--datei-primary:"),
        "the theme's tokens"
    );
    let (status, headers, _) = get(&router, "/datei/0001/logo.svg").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "image/svg+xml");
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn a_project_whose_theme_has_a_break_builds_serves_the_valid_part_and_logs_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let broken = themed().replace(r#"fonts = ["Jost"]"#, r#"fonts = ["Jost", "Nowhere Grotesk"]"#);
    activate(&datei, port(vec![("0001", project_with(broken))])).await;
    let router = router(&datei);
    let (status, _, css) = get(&router, "/datei/0001/theme.css").await;
    assert_eq!(status, 200);
    assert!(
        String::from_utf8(css).unwrap().contains("--datei-primary:"),
        "the valid tokens are kept"
    );
    assert!(logs_contain("project_id=0001"));
    assert!(logs_contain("Nowhere Grotesk"));
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn a_read_that_panics_inside_the_pool_answers_a_logged_500() {
    let dir = tempfile::tempdir().unwrap();
    datei_server_testing::fixture_model(dir.path(), "0001");
    let state = datei_server::serve::build_readonly_state(
        dir.path(),
        "/datei".parse().unwrap(),
        &BTreeSet::new(),
        &datei_server_testing::Names::default(),
    )
    .await
    .unwrap();
    let project = state.ready(&shortcode("0001")).expect("the project is ready");
    let router = Router::new().nest("/datei", datei_server::serve::serve_router(Arc::new(state)));
    project.db.panic_on_next_read();
    let (status, _, body) = get(&router, "/datei/0001").await;
    assert_eq!(status, 500);
    assert!(
        !String::from_utf8(body).unwrap().contains("panics"),
        "the panic is not rendered"
    );
    assert!(logs_contain("a read panics"));
    assert_eq!(get(&router, "/datei/0001").await.0, 200, "the pool serves the next read");
}

/// Holds every file read of a port's builds once armed, until released, and tells that a read
/// reached it.
#[derive(Default)]
struct Hold {
    armed: AtomicBool,
    reached: AtomicBool,
    latch: Latch,
}

impl Hold {
    fn port(self: &Arc<Self>, fake: Arc<FakeDateiFiles>) -> HookedPort {
        let hold = self.clone();
        HookedPort::new(fake, move |_| {
            if hold.armed.load(Ordering::SeqCst) {
                hold.reached.store(true, Ordering::SeqCst);
                hold.latch.wait();
            }
        })
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn reached(&self) -> bool {
        self.reached.load(Ordering::SeqCst)
    }
}

/// The first unit of `main` of the project `sc`, whose unit list shows each file's title:
/// `a/one.xml`'s is "One".
async fn first_unit(router: &Router, sc: &str) -> (u16, String) {
    let (status, _, body) = get(router, &format!("/datei/{sc}/main/chunk/0")).await;
    (status, String::from_utf8(body).unwrap())
}

/// The fixture with `a/one.xml`'s title "One" written as "Uno", as a new generation brings it.
fn renamed() -> FakeProject {
    let one = LogicalPath::new("a/one.xml").unwrap();
    let fake = FakeDateiFiles::new();
    fake.put(shortcode("0001"), fixture_project());
    let text = String::from_utf8(fake.project(&shortcode("0001")).unwrap().file(&one).unwrap()).unwrap();
    fixture_project().with_file(&one, text.replace("<title>One</title>", "<title>Uno</title>"))
}

/// What the first unit shows of `a/one.xml`'s title, before and after [`renamed`].
const ONE: &str = ">One<";
const UNO: &str = ">Uno<";

/// The shortcode [`announcements_handled`] adds; it sorts after every other project of these tests.
const LAST: &str = "0F00";

/// Waits until start-up serves `started`, then until the [`announcements_handled`].
async fn caught_up(fake: &FakeDateiFiles, router: &Router, started: &str) {
    until_status(router, &format!("/datei/{started}"), 200).await;
    announcements_handled(fake, router).await;
}

/// Announces the project [`LAST`] and waits until it is served: every announcement sent before has
/// been handled by then.
async fn announcements_handled(fake: &FakeDateiFiles, router: &Router) {
    fake.put(shortcode(LAST), fixture_project());
    fake.announce(&shortcode(LAST));
    until_status(router, &format!("/datei/{LAST}"), 200).await;
}

/// Catches a project's old and new model taking disk side by side, and a half-built model served.
#[tokio::test(flavor = "multi_thread")]
async fn while_an_announced_rebuild_is_held_the_old_model_is_gone_and_the_project_answers_503_then_from_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let hold = Arc::new(Hold::default());
    let shutdown = no_shutdown();
    let activation = following(&datei, Arc::new(hold.port(fake.clone())), &shutdown);
    let router = router(&datei);
    until("0001 shows ONE", || async { first_unit(&router, "0001").await.1.contains(ONE) }).await;

    fake.put(shortcode("0001"), renamed());
    hold.arm();
    fake.announce(&shortcode("0001"));
    until("the rebuild reads a file", || async { hold.reached() }).await;
    until("the old model's file is deleted before the new one is built", || async {
        listing(dir.path()).iter().all(|name| name != "0001.N.sqlite")
    })
    .await;
    assert_eq!(
        first_unit(&router, "0001").await.0,
        503,
        "the project answers 503 during its rebuild"
    );

    hold.latch.release();
    until("0001 shows UNO", || async { first_unit(&router, "0001").await.1.contains(UNO) }).await;
    assert_eq!(listing(dir.path()), ["0001.N.sqlite"], "one model of the project");
    stop(activation).await;
}

/// Catches a failed build serving a model of the project.
#[tokio::test(flavor = "multi_thread")]
async fn an_announced_build_whose_configuration_fails_leaves_the_project_answering_503() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let files = Arc::new(HookedPort::new(fake.clone(), |_| {}));
    let shutdown = no_shutdown();
    let activation = following(&datei, files.clone(), &shutdown);
    let router = router(&datei);
    until("0001 shows ONE", || async { first_unit(&router, "0001").await.1.contains(ONE) }).await;

    fake.put(shortcode("0001"), project_with("this is = not [ toml"));
    fake.announce(&shortcode("0001"));
    announcements_handled(&fake, &router).await;
    assert_eq!(files.configuration_reads("0001"), 2, "the announced build ran");
    assert_eq!(first_unit(&router, "0001").await.0, 503);
    stop(activation).await;
}

/// Catches a transient port error withdrawing a project, and the retry not running.
#[tokio::test(flavor = "multi_thread")]
async fn an_announcement_while_the_port_cannot_give_the_project_keeps_the_old_model_and_tries_once_more() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei_retrying_after(dir.path(), &[], Duration::from_secs(5));
    let fake = port(vec![("0001", fixture_project())]);
    let files = Arc::new(HookedPort::new(fake.clone(), |_| {}));
    let shutdown = no_shutdown();
    let activation = following(&datei, files.clone(), &shutdown);
    let router = router(&datei);
    until("0001 shows ONE", || async { first_unit(&router, "0001").await.1.contains(ONE) }).await;

    files.unavailable.lock().unwrap().insert(shortcode("0001"));
    fake.put(shortcode("0001"), renamed());
    fake.announce(&shortcode("0001"));
    caught_up(&fake, &router, "0001").await;
    let (status, page) = first_unit(&router, "0001").await;
    assert_eq!(status, 200);
    assert!(page.contains(ONE), "from its old model");

    files.unavailable.lock().unwrap().clear();
    until("0001 shows UNO", || async { first_unit(&router, "0001").await.1.contains(UNO) }).await;
    stop(activation).await;
}

/// Catches one build per announcement.
#[tokio::test(flavor = "multi_thread")]
async fn announcements_for_a_project_during_its_held_build_lead_to_one_further_build() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let hold = Arc::new(Hold::default());
    let files = Arc::new(hold.port(fake.clone()));
    let shutdown = no_shutdown();
    let activation = following(&datei, files.clone(), &shutdown);
    let router = router(&datei);
    until_status(&router, "/datei/0001", 200).await;

    hold.arm();
    fake.announce(&shortcode("0001"));
    until("the rebuild reads a file", || async { hold.reached() }).await;
    for _ in 0..3 {
        fake.announce(&shortcode("0001"));
    }
    hold.latch.release();
    caught_up(&fake, &router, "0001").await;
    assert_eq!(
        files.configuration_reads("0001"),
        3,
        "start-up's build, the held build and one further build"
    );
    stop(activation).await;
}

/// Catches the redundant rebuild of a project start-up built after the announcement.
#[tokio::test(flavor = "multi_thread")]
async fn an_announcement_sent_before_a_projects_start_up_build_began_leads_to_no_further_build() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let mut files = HookedPort::new(fake.clone(), |_| {});
    let announcing = fake.clone();
    files.before_listing = Some(Box::new(move || announcing.announce(&shortcode("0001"))));
    let files = Arc::new(files);
    let shutdown = no_shutdown();
    let activation = following(&datei, files.clone(), &shutdown);
    let router = router(&datei);

    caught_up(&fake, &router, "0001").await;
    assert_eq!(files.configuration_reads("0001"), 1, "start-up's build alone");
    stop(activation).await;
}

/// Catches the map knowing only start-up's listing.
#[tokio::test(flavor = "multi_thread")]
async fn an_announced_project_start_up_did_not_list_is_added_and_one_the_port_no_longer_has_is_withdrawn() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project()), ("0002", fixture_project())]);
    let hold = Arc::new(Hold::default());
    let shutdown = no_shutdown();
    let activation = following(&datei, Arc::new(hold.port(fake.clone())), &shutdown);
    let router = router(&datei);
    until_status(&router, "/datei/0002", 200).await;

    fake.put(shortcode("0003"), fixture_project());
    hold.arm();
    fake.announce(&shortcode("0003"));
    until("the build reads a file", || async { hold.reached() }).await;
    assert_unavailable(&router, "/datei/0003").await;
    hold.latch.release();
    until_status(&router, "/datei/0003", 200).await;

    fake.remove(&shortcode("0001"));
    fake.announce(&shortcode("0001"));
    until_status(&router, "/datei/0001", 404).await;
    fake.put(shortcode("0002"), FakeProject::new().with_layout("<x/>"));
    fake.announce(&shortcode("0002"));
    until_status(&router, "/datei/0002", 404).await;
    stop(activation).await;
}

/// Catches a panic of the port ending the follow.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_in_one_round_does_not_stop_the_next_announcement_from_being_built() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let files = Arc::new(HookedPort::new(fake.clone(), |_| {}));
    let shutdown = no_shutdown();
    let activation = following(&datei, files.clone(), &shutdown);
    let router = router(&datei);
    until_status(&router, "/datei/0001", 200).await;

    fake.put(shortcode("0001"), fixture_project().with_configuration_answer(FakeFile::Panic));
    fake.announce(&shortcode("0001"));
    until("the panicking read", || async { files.configuration_reads("0001") == 2 }).await;
    caught_up(&fake, &router, "0001").await;

    fake.put(shortcode("0001"), fixture_project());
    fake.announce(&shortcode("0001"));
    until_status(&router, "/datei/0001", 200).await;
    stop(activation).await;
}

/// Catches the follow holding the runtime open.
#[tokio::test(flavor = "multi_thread")]
async fn setting_the_shutdown_flag_during_an_announced_build_makes_the_activation_return() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let hold = Arc::new(Hold::default());
    let shutdown = no_shutdown();
    let activation = following(&datei, Arc::new(hold.port(fake.clone())), &shutdown);
    let router = router(&datei);
    until("0001 shows ONE", || async { first_unit(&router, "0001").await.1.contains(ONE) }).await;

    fake.put(shortcode("0001"), renamed());
    hold.arm();
    fake.announce(&shortcode("0001"));
    until("the rebuild reads a file", || async { hold.reached() }).await;
    shutdown.store(true, Ordering::SeqCst);
    hold.latch.release();
    stop(activation).await;
    assert_eq!(first_unit(&router, "0001").await.0, 503, "the cancelled build served nothing");
    // The dropped model's file goes on a thread of its own once its last holder drops it.
    until("no model, no building file and no marker", || async {
        listing(dir.path()).is_empty()
    })
    .await;
}

/// Catches a project failed by its marker being built on an announcement, which would run the
/// build that crashed the process again.
#[tokio::test(flavor = "multi_thread")]
async fn an_announced_project_whose_marker_failed_it_at_start_is_not_built() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("0002.rebuilding"), "attempts=2\nstarted=1700000000\n").unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project()), ("0002", fixture_project())]);
    let files = Arc::new(HookedPort::new(fake.clone(), |_| {}));
    let shutdown = no_shutdown();
    let activation = following(&datei, files.clone(), &shutdown);
    let router = router(&datei);
    until_status(&router, "/datei/0001", 200).await;

    fake.announce(&shortcode("0002"));
    caught_up(&fake, &router, "0001").await;
    assert_eq!(files.configuration_reads("0002"), 0);
    assert_unavailable(&router, "/datei/0002").await;
    stop(activation).await;
}

/// Catches a port that failed start-up's listing leaving DaTEI at 503 until a restart.
#[tokio::test(flavor = "multi_thread")]
async fn when_start_up_could_not_list_the_projects_the_next_announcement_runs_start_up_again() {
    let dir = tempfile::tempdir().unwrap();
    let datei = datei(dir.path(), &[]);
    let fake = port(vec![("0001", fixture_project())]);
    let mut files = HookedPort::new(fake.clone(), |_| {});
    files.listing_failures = AtomicU32::new(1);
    let listed = Arc::new(AtomicBool::new(false));
    let listing_seen = listed.clone();
    files.before_listing = Some(Box::new(move || listing_seen.store(true, Ordering::SeqCst)));
    let shutdown = no_shutdown();
    let activation = following(&datei, Arc::new(files), &shutdown);
    let router = router(&datei);
    until("start-up lists", || async { listed.load(Ordering::SeqCst) }).await;
    assert_unavailable(&router, "/datei/0001").await;

    fake.announce(&shortcode("0001"));
    until_status(&router, "/datei/0001", 200).await;
    stop(activation).await;
}
