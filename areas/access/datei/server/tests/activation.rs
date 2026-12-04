//! DaTEI's activation: projects listed by the port, built one at a time into the read-model
//! directory, each answering 503 until ready and failing alone; the directory's start-up cleanup,
//! the Rebuild marker, cancellation and the gate's 503 before discovery.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use axum::Router;
use datei_core_testing::ProjectBuilder;
use datei_ports::{DateiFiles, FileSource, LogicalPath, PortError, ProjectNames, Shortcode};
use datei_ports_fake::{FakeDateiFiles, FakeFile, FakeProject, FakeProjectNames};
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
    Arc::new(Datei::new(&DateiConfig {
        base: "/datei".parse().unwrap(),
        read_model_dir: dir.to_path_buf(),
        hidden: hidden.iter().map(|sc| shortcode(sc)).collect(),
    }))
}

fn router(datei: &Datei) -> Router {
    Router::new().nest("/datei", datei.router())
}

/// Runs the activation on a blocking thread, as a host does, inside the test's span so that its
/// logs are the test's.
async fn activate_with(
    datei: &Arc<Datei>,
    files: Arc<dyn DateiFiles>,
    names: Arc<dyn ProjectNames>,
    shutdown: Arc<AtomicBool>,
    faults: Faults,
) {
    let (datei, span) = (datei.clone(), tracing::Span::current());
    tokio::task::spawn_blocking(move || {
        let _entered = span.enter();
        datei.activate_with(files, names, shutdown, &faults);
    })
    .await
    .expect("the activation returns");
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

/// The names of the files and directories in `dir`, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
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

/// A port over a fake whose sources call `hook` before every file they read, and whose
/// `projects()` may be replaced by an answer of its own.
struct HookedPort {
    inner: Arc<FakeDateiFiles>,
    hook: Arc<dyn Fn(&Shortcode) + Send + Sync>,
    listing: Option<Result<Vec<Shortcode>, ()>>,
}

impl HookedPort {
    fn new(inner: Arc<FakeDateiFiles>, hook: impl Fn(&Shortcode) + Send + Sync + 'static) -> Self {
        Self { inner, hook: Arc::new(hook), listing: None }
    }
}

impl DateiFiles for HookedPort {
    fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
        match &self.listing {
            None => self.inner.projects(),
            Some(Ok(listed)) => Ok(listed.clone()),
            Some(Err(())) => Err(PortError::unavailable(None, std::io::Error::other("the bucket is away"))),
        }
    }

    fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
        let inner = self.inner.project(shortcode)?;
        Ok(Box::new(HookedSource {
            shortcode: shortcode.clone(),
            inner,
            hook: self.hook.clone(),
        }))
    }
}

struct HookedSource {
    shortcode: Shortcode,
    inner: Box<dyn FileSource>,
    hook: Arc<dyn Fn(&Shortcode) + Send + Sync>,
}

impl FileSource for HookedSource {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        self.inner.layout()
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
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

/// Polls `uri` until it answers `want`, for up to a minute.
async fn eventually(router: &Router, uri: &str, want: u16) {
    for _ in 0..600 {
        if status(router, uri).await == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{uri} never answered {want}");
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
        "/datei/0001/index/persons",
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
    assert_eq!(listing(dir.path()), ["0001.sqlite"]);
    let router = router(&datei);
    assert_eq!(status(&router, "/datei/0001/main/chunk/0").await, 200);
    assert_eq!(status(&router, "/datei/0001/search?q=Hello").await, 200);
    assert_eq!(listing(dir.path()), ["0001.sqlite"]);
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
    assert_eq!(listing(dir.path()), ["0001.sqlite"]);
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
    eventually(&router, "/datei/0001/main/chunk/0", 200).await;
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
    let conn = rusqlite::Connection::open(dir.path().join("0001.sqlite")).unwrap();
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
async fn start_up_removes_planted_models_building_files_and_sidecars_and_keeps_anything_else() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "0001.sqlite",
        "0001.sqlite-wal",
        "0002.building.sqlite",
        "0002.building.sqlite-shm",
        "0003.sqlite-journal",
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
    assert_eq!(listing(dir.path()), ["0001.sqlite", "0002.rebuilding"]);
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
    assert_eq!(listing(&dir), ["0001.sqlite"]);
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
    assert_eq!(listing(dir.path()), ["0001.sqlite"]);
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
    assert_eq!(listing(dir.path()), ["0001.sqlite"]);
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
