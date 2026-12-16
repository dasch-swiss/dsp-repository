//! The Rebuild builds a read model from a project's files and a configuration document.

use datei_ports::{FileSource, PortError};
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles, ProjectFilesError};
use datei_store_build::ir::config_doc::{ConfigDoc, ConfigEntryDoc, FileBindingDoc, ViewDoc};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use datei_store_build::rebuild::{
    rebuild, ArtefactRefProblem, RebuildError, RebuildProgress, RebuildReport, RebuildStep, StepFailure,
};
use datei_store_build_testing::{self as rebuild_fixture, builder_where, fixture, project_files_where};
use rusqlite::Connection;

/// The columns that hold the wall clock, as `(table, column)`; the seventh
/// wall-clock value, `project_meta.created_at`, is a row, left out by key
/// in [`table_rows`].
const WALL_CLOCK: [(&str, &str); 6] = [
    ("source_files", "loaded_at"),
    ("driving_file_registry", "loaded_at"),
    ("search_index_meta", "built_at"),
    ("field_meta", "built_at"),
    ("nav_prepared_meta", "built_at"),
    ("output_assets", "updated_at"),
];

/// The name of every table of the database but the FTS5 virtual ones, which
/// cannot be scanned; their shadow tables are compared.
fn tables(db: &mut IrDb) -> Vec<String> {
    db.with_lifecycle_tx(|tx| {
        let mut stmt = tx.conn().prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
             AND sql NOT LIKE 'CREATE VIRTUAL TABLE%' ORDER BY name",
        )?;
        let names = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(names)
    })
    .expect("tables")
}

/// Every row of `table`, each column as text (a blob as hex), without the wall-clock
/// columns, ordered by all columns.
fn rows(db: &mut IrDb, table: &str) -> Vec<Vec<Option<String>>> {
    db.with_lifecycle_tx(|tx| Ok(table_rows(tx.conn(), table))).expect("read")
}

fn table_rows(conn: &Connection, table: &str) -> Vec<Vec<Option<String>>> {
    let columns: Vec<String> = conn
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
        .expect("table_info")
        .query_map([], |r| r.get::<_, String>(0))
        .expect("columns")
        .map(|c| c.expect("column"))
        .filter(|c| !WALL_CLOCK.contains(&(table, c.as_str())))
        .collect();
    let select: Vec<String> = columns
        .iter()
        .map(|c| format!("CASE typeof(\"{c}\") WHEN 'blob' THEN hex(\"{c}\") ELSE CAST(\"{c}\" AS TEXT) END"))
        .collect();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {} FROM \"{table}\"{} ORDER BY {}",
            select.join(", "),
            match table {
                // `project_meta` holds its wall-clock value as a row.
                "project_meta" => " WHERE key <> 'created_at'",
                _ => "",
            },
            (1..=columns.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(", ")
        ))
        .expect("select");
    stmt.query_map([], |r| (0..columns.len()).map(|i| r.get::<_, Option<String>>(i)).collect())
        .expect("rows")
        .map(|r| r.expect("row"))
        .collect()
}

fn rebuilt(files: &ProjectFiles, doc: &ConfigDoc) -> (IrDb, RebuildReport) {
    let mut db = IrDb::open_in_memory().expect("open");
    let report = rebuild(&mut db, files, doc, |_| {}).expect("rebuild");
    (db, report)
}

/// The step and cause of a Rebuild that failed in a step.
fn step_failure(result: Result<RebuildReport, RebuildError>) -> (RebuildStep, StepFailure) {
    match result.expect_err("the rebuild fails") {
        RebuildError::Step { step, cause } => (step, *cause),
        other => panic!("expected a step failure, got {other:?}"),
    }
}

fn rebuild_into_new_db(files: &ProjectFiles, doc: &ConfigDoc) -> Result<RebuildReport, RebuildError> {
    let mut db = IrDb::open_in_memory().expect("open");
    rebuild(&mut db, files, doc, |_| {})
}

fn path(p: &str) -> LogicalPath {
    LogicalPath::new(p).expect("a logical path")
}

#[test]
fn the_fixture_rebuilds_and_every_source_file_has_its_layout_hash() {
    let (files, doc) = fixture();
    let (db, report) = rebuilt(&files, &doc);

    let rows = db.list_source_files().expect("rows");
    let paths: Vec<&str> = rows.iter().map(|r| r.original_path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "a/one.xml",
            "b/two.xml",
            "odd/child.odd",
            "odd/parent.odd",
            "registers/persons.xml",
            "style.css"
        ]
    );
    let layout = files.layout().clone();
    for row in &rows {
        let entry = layout.by_path(&path(&row.original_path)).expect("entry");
        assert_eq!(
            row.content_hash.as_deref(),
            entry.hash.map(|h| h.to_string()).as_deref(),
            "{}",
            row.original_path
        );
    }

    assert_eq!(report.driving_files.len(), 1);
    assert_eq!(report.tocs.len(), 2);
    let (name, _, images) = &report.image_maps[0];
    assert_eq!((name.as_str(), images.rules, images.table_rows), ("images", 1, 1));
    assert!(report.search.is_some());
}

#[test]
fn test_rebuild_duplicate_place_reports_realisation_findings() {
    let (files, mut doc) = fixture();
    let table: toml::Table = r#"
[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
[[realisation]]
name = "also-corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
"#
    .parse()
    .expect("toml");
    doc.project.realisation = table["realisation"].clone().try_into().expect("realisations");

    let (_, report) = rebuilt(&files, &doc);

    assert_eq!(report.realisations.findings.len(), 1, "{:?}", report.realisations.findings);
    assert_eq!(report.realisations.diplomatic.len(), 2);
}

#[test]
fn test_rebuild_segment_over_the_readings_cap_is_reported() {
    use datei_store_build::ir::search_index::Diagnostic;

    let apps = "<app><lem>a</lem><rdg>b</rdg></app> ".repeat(5);
    let edition = format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>One</title></titleStmt><publicationStmt><p>P</p></publicationStmt><sourceDesc><p>S</p></sourceDesc></fileDesc></teiHeader><text><body><p xml:id="x">{apps}</p></body></text></TEI>"#
    );
    let mut project = builder_where(|p| p != "a/one.xml");
    project
        .insert(path("a/one.xml"), FileRole::Edition, edition.into_bytes())
        .expect("a layout entry");
    let files = ProjectFiles::open(project.into_source()).expect("the project opens");

    let (_, report) = rebuilt(&files, &rebuild_fixture::config());

    let search = report.search.expect("the search index is built");
    let caps: Vec<(&str, u64)> = search
        .diagnostics
        .iter()
        .filter_map(|d| match d {
            Diagnostic::Cap { file, combinations, .. } => Some((file.as_str(), *combinations)),
            Diagnostic::OutsideWindows { .. } => None,
        })
        .collect();
    assert_eq!(caps, [("a/one.xml", 32)]);
}

#[test]
fn rebuilding_the_fixture_twice_gives_the_same_rows() {
    let (files, doc) = fixture();
    let (mut first, _) = rebuilt(&files, &doc);
    let (mut second, _) = rebuilt(&files, &doc);

    let tables = tables(&mut first);
    assert_eq!(tables, self::tables(&mut second));
    for table in &tables {
        assert_eq!(rows(&mut first, table), rows(&mut second, table), "{table}");
    }
    assert!(!rows(&mut first, "nodes").is_empty());
    assert!(!rows(&mut first, "search_rows").is_empty());
    assert!(!rows(&mut first, "image_anchor").is_empty());
}

#[test]
fn the_progress_counts_every_edition_and_forwards_the_search() {
    let (files, doc) = fixture();
    let mut db = IrDb::open_in_memory().expect("open");
    let mut editions = Vec::new();
    let mut searched = 0;
    rebuild(&mut db, &files, &doc, |p| match p {
        RebuildProgress::EditionsLoaded { done, total } => editions.push((done, total)),
        RebuildProgress::Search(_) => searched += 1,
        RebuildProgress::StepStarted(_) => {}
    })
    .expect("rebuild");
    assert_eq!(editions, [(1, 3), (2, 3), (3, 3)]);
    assert!(searched > 0);
}

#[test]
fn the_steps_start_in_order() {
    let (files, doc) = fixture();
    let mut db = IrDb::open_in_memory().expect("open");
    let mut started = Vec::new();
    rebuild(&mut db, &files, &doc, |p| {
        if let RebuildProgress::StepStarted(step) = p {
            started.push(step);
        }
    })
    .expect("rebuild");
    assert_eq!(started, RebuildStep::ALL);
}

#[test]
fn a_project_without_an_odd_or_a_css_rebuilds() {
    let files = project_files_where(|p| !p.ends_with(".odd") && !p.ends_with(".css"));
    let (mut db, _) = rebuilt(&files, &rebuild_fixture::config());
    assert_eq!(rows(&mut db, "source_files").len(), 3);
}

#[test]
fn a_project_whose_every_view_is_left_out_of_search_builds_no_search_index() {
    let mut doc = rebuild_fixture::config();
    for view in &mut doc.views {
        view.config
            .push(ConfigEntryDoc { key: "search.exclude".into(), value: "true".into() });
    }
    assert!(doc.project.search_profile.is_none());
    let (mut db, report) = rebuilt(&project_files_where(|_| true), &doc);
    assert!(report.search.is_none());
    assert_eq!(report.driving_files.len(), 1);
    assert!(rows(&mut db, "search_rows").is_empty());
}

/// A source that lacks the file at `missing`.
struct Missing {
    files: Box<dyn FileSource>,
    missing: &'static str,
}

impl FileSource for Missing {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        self.files.layout()
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
        self.files.configuration()
    }

    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
        if path.as_str() == self.missing {
            return Err(PortError::NotFound { path: Some(path.clone()) });
        }
        self.files.file(path)
    }
}

#[test]
fn a_layout_entry_without_bytes_fails_the_load() {
    let doc = rebuild_fixture::config();
    let files = ProjectFiles::open(Box::new(Missing {
        files: builder_where(|_| true).into_source(),
        missing: "b/two.xml",
    }))
    .expect("the project opens");

    let (step, cause) = step_failure(rebuild_into_new_db(&files, &doc));
    assert_eq!(step, RebuildStep::LoadEditions);
    assert!(
        matches!(
            &cause,
            StepFailure::Ir(IrError::Files(ProjectFilesError::Read { path: p, .. }))
                if *p == path("b/two.xml")
        ),
        "{cause:?}"
    );
}

#[test]
fn every_edition_that_does_not_parse_is_named() {
    let mut files = builder_where(|p| p == "a/one.xml");
    for bad in ["bad/x.xml", "bad/y.xml"] {
        files
            .insert(path(bad), FileRole::Edition, b"<TEI><unclosed>".to_vec())
            .expect("insert");
    }
    let files = ProjectFiles::open(files.into_source()).expect("the project opens");
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &rebuild_fixture::config()));
    assert_eq!(step, RebuildStep::LoadEditions);
    let StepFailure::EditionsFailed(failed) = cause else {
        panic!("expected EditionsFailed, got {cause:?}");
    };
    let paths: Vec<&str> = failed.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["bad/x.xml", "bad/y.xml"]);
}

fn view<'a>(doc: &'a mut ConfigDoc, name: &str) -> &'a mut ViewDoc {
    doc.views.iter_mut().find(|v| v.name == name).expect("the fixture's view")
}

#[test]
fn an_invalid_configuration_fails_applying_it() {
    let mut doc = rebuild_fixture::config();
    let books = doc.project.tocs[0].clone();
    doc.project.tocs.push(books);
    let (files, _) = fixture();
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &doc));
    assert_eq!(step, RebuildStep::ApplyConfiguration);
    assert!(
        matches!(&cause, StepFailure::Ir(IrError::InvalidConfig(m)) if m.contains("books")),
        "{cause:?}"
    );
}

#[test]
fn a_view_binding_a_path_outside_the_layout_fails_applying_the_configuration() {
    let (files, mut doc) = fixture();
    view(&mut doc, "main").files.push(FileBindingDoc {
        original_path: "c/nowhere.xml".into(),
        kind: "tei".into(),
        sort_index: 2,
    });
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &doc));
    assert_eq!(step, RebuildStep::ApplyConfiguration);
    let StepFailure::Ir(IrError::UnresolvedConfigRef(message)) = &cause else {
        panic!("expected UnresolvedConfigRef, got {cause:?}");
    };
    assert!(message.contains("c/nowhere.xml"), "{message}");
}

#[test]
fn a_driving_file_outside_the_layout_fails_loading_the_artefacts() {
    let files = project_files_where(|p| p != "driving.xml");
    let doc = rebuild_fixture::config();
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &doc));
    assert_eq!(step, RebuildStep::LoadArtefacts);
    let StepFailure::DrivingFile { view, problem, .. } = cause else {
        panic!("expected DrivingFile, got {cause:?}");
    };
    assert_eq!(view, "driven");
    assert!(matches!(problem, ArtefactRefProblem::NotInLayout));
}

#[test]
fn a_driving_file_on_a_file_based_view_fails_applying_the_configuration() {
    // `validate_definitions` refuses it while the configuration applies.
    let (files, mut doc) = fixture();
    view(&mut doc, "main").driving_file = Some(path("driving.xml"));
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &doc));
    assert_eq!(step, RebuildStep::ApplyConfiguration);
    let StepFailure::Ir(IrError::InvalidConfig(message)) = &cause else {
        panic!("expected InvalidConfig, got {cause:?}");
    };
    assert!(message.contains("main"), "{message}");
}

#[test]
fn a_searched_file_driven_view_without_a_driving_file_fails_loading_the_artefacts() {
    let (files, mut doc) = fixture();
    view(&mut doc, "driven").driving_file = None;
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &doc));
    assert_eq!(step, RebuildStep::LoadArtefacts);
    let StepFailure::SearchedViewWithoutDrivingFile { view } = cause else {
        panic!("expected SearchedViewWithoutDrivingFile, got {cause:?}");
    };
    assert_eq!(view, "driven");
}

#[test]
fn a_toc_listed_under_another_role_fails_loading_the_artefacts() {
    // `toc.xml` is in the layout as an edition, not as a TOC.
    let mut files = builder_where(|p| p != "toc.xml");
    files
        .insert(path("toc.xml"), FileRole::Edition, rebuild_fixture::TOC.as_bytes().to_vec())
        .expect("insert");
    let files = ProjectFiles::open(files.into_source()).expect("the project opens");
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &rebuild_fixture::config()));
    assert_eq!(step, RebuildStep::LoadArtefacts);
    let StepFailure::Toc { name, problem, .. } = cause else {
        panic!("expected Toc, got {cause:?}");
    };
    assert_eq!(name, "books");
    assert!(matches!(problem, ArtefactRefProblem::WrongRole(FileRole::Edition)));
}

#[test]
fn an_image_map_listed_under_another_role_fails_loading_the_artefacts() {
    let mut files = builder_where(|p| p != "images/map.toml");
    files
        .insert(
            path("images/map.toml"),
            FileRole::Toc,
            rebuild_fixture::IMAGE_MAP.as_bytes().to_vec(),
        )
        .expect("insert");
    let files = ProjectFiles::open(files.into_source()).expect("the project opens");
    let (step, cause) = step_failure(rebuild_into_new_db(&files, &rebuild_fixture::config()));
    assert_eq!(step, RebuildStep::LoadArtefacts);
    let StepFailure::ImageMap { name, problem, .. } = cause else {
        panic!("expected ImageMap, got {cause:?}");
    };
    assert_eq!(name, "images");
    assert!(matches!(problem, ArtefactRefProblem::WrongRole(FileRole::Toc)));
}

#[test]
fn a_malformed_image_table_fails_loading_the_artefacts_naming_its_line() {
    let mut files = builder_where(|p| p != "images/pages.csv");
    files
        .insert(path("images/pages.csv"), FileRole::ImageTable, b"key,value,label\nx\n".to_vec())
        .expect("insert");
    let files = ProjectFiles::open(files.into_source()).expect("the project opens");
    let (_, cause) = step_failure(rebuild_into_new_db(&files, &rebuild_fixture::config()));
    let StepFailure::ImageMap { problem: ArtefactRefProblem::Load(e), .. } = cause else {
        panic!("expected an image map load failure, got {cause:?}");
    };
    assert_eq!(
        e.to_string(),
        "images/pages.csv, line 2: the record has 1 fields; the header has 3"
    );
}

#[test]
fn a_database_that_holds_rows_is_refused() {
    let (files, doc) = fixture();
    let mut db = IrDb::open_in_memory().expect("open");
    rebuild(&mut db, &files, &doc, |_| {}).expect("rebuild");

    let err = rebuild(&mut db, &files, &doc, |_| {}).unwrap_err();
    assert!(matches!(err, RebuildError::NotEmpty), "{err:?}");
}
