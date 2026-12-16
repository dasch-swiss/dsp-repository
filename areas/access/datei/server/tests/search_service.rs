//! The presenter's search service: availability, the concurrency limit and
//! its budget, view/set validation, republishing and the read path.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use datei_server::search_service::{
    LandingAt, PageNotice, ProjectSearch, SearchFailure, SearchPage, SearchService, SearchState,
};
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::search_dimensions::Dimension;
use datei_store_build::ir::search_query::{Content, LandingMarks, Notice, Wildcard, BUDGET, UNITS};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, driving_file, search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_web::presenter::search_url::{Build, Hit, Landing, SearchRequest, TargetRequest, UrlNotice};
use datei_web::viewer::RequestParams;
use tempfile::TempDir;

use crate::support;

/// A view: its label, its body and its `view_config` rows.
type ViewDef<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

/// One window over the one file of the second view.
const DRIVING_ONE_WINDOW: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>
  <linkGrp type="alignment" xml:id="w1" domains="#wA"><link xml:id="w1.1" target="1-Driven.xml#p1"/></linkGrp>
</standOff></TEI>"##;

const CHAPTERS: &str = r#"[{"id":"chapters","name":"Chapters","element":"p"}]"#;

/// A live (WAL) IR DB at `dir` holding `defs` and the dimensions of
/// `dimensions` (a JSON list; empty for none), indexed when `index`.
fn live(dir: &Path, defs: &[ViewDef], dimensions: &str, index: bool) {
    let mut db = IrDb::open(&dir.join(".tei-ir.sqlite")).expect("open");
    for (n, (label, body, config)) in defs.iter().enumerate() {
        let view = db.ensure_view(label).expect("view");
        let unique = format!("{n}-{label}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&unique).unwrap(),
                &unique,
                ViewFileKind::Tei,
            )
            .expect("register");
        let tei =
            format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
        for (key, value) in *config {
            db.with_lifecycle_tx(|tx| {
                Ok(tx.conn().execute(
                    "INSERT OR REPLACE INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                    rusqlite::params![view.0, key, value],
                )?)
            })
            .expect("config");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
    }
    if !dimensions.is_empty() {
        let list: Vec<Dimension> = serde_json::from_str(dimensions).expect("dimensions");
        db.with_lifecycle_tx(|tx| IrDb::set_search_dimensions_in_conn(tx.conn(), &list))
            .expect("set dimensions");
    }
    if index {
        search_index::build(&mut db, |_| {}).expect("build");
    }
    db.close().expect("close");
}

/// `defs` published as `assets/0001`: a rollback-journal snapshot of a
/// live DB, as a published bundle is.
fn published(defs: &[ViewDef], index: bool) -> TempDir {
    published_with(defs, "", index)
}

/// [`published`] with the dimensions of `dimensions`.
fn published_with(defs: &[ViewDef], dimensions: &str, index: bool) -> TempDir {
    let work = TempDir::new().expect("tempdir");
    live(work.path(), defs, dimensions, index);
    support::publish_all(work.path(), &support::shortcode("0001"))
}

fn project_labels() -> HashMap<datei_ports::Shortcode, String> {
    HashMap::from([(support::shortcode("0001"), "Proj".into())])
}

/// The slug of each view of the project, in view order.
async fn slugs(db: &ReadModel) -> Vec<String> {
    db.with_read_conn(|c| {
        Ok(ir_db::list_views_with_slug_and_label_in_conn(c)?
            .into_iter()
            .map(|(_, slug, _)| slug)
            .collect())
    })
    .await
    .expect("slugs")
}

struct Published {
    _assets: TempDir,
    db: Arc<ReadModel>,
    project: Arc<ProjectSearch>,
}

async fn open(defs: &[ViewDef<'_>]) -> Published {
    open_published(defs, None).await
}

/// `defs` published with the presenter entry's `views` restriction.
async fn open_published(defs: &[ViewDef<'_>], views: Option<Vec<&str>>) -> Published {
    open_with(defs, "", views).await
}

/// `defs` with the dimensions of `dimensions`, published with the
/// presenter entry's `views` restriction.
async fn open_with(defs: &[ViewDef<'_>], dimensions: &str, views: Option<Vec<&str>>) -> Published {
    let assets = published_with(defs, dimensions, true);
    if let Some(views) = views {
        support::set_published_views(&assets.path().join("0001.sqlite"), &views);
    }
    let state = crate::support::state(assets.path(), project_labels(), Default::default())
        .await
        .expect("state");
    let target = state.search("0001").expect("search available");
    Published { _assets: assets, db: target.db, project: target.project }
}

async fn run(service: &SearchService, p: &Published, request: SearchRequest) -> Result<SearchPage, SearchFailure> {
    service
        .run(p.db.clone(), p.project.clone(), request, Vec::new(), Instant::now())
        .await
}

fn labels(page: &SearchPage) -> Vec<String> {
    match &page.state {
        SearchState::Found { results, .. } => results.views.iter().map(|v| v.label.clone()).collect(),
        other => panic!("{other:?}"),
    }
}

const TWO: &[ViewDef] = &[
    ("Open", "<p>rot blau</p>", &[("search.result_sets", CHAPTERS)]),
    ("Hidden", "<p>rot</p>", &[("search.exclude", "true")]),
    ("Other", "<p>rot gruen</p>", &[]),
];

#[tokio::test]
async fn a_search_finds_a_word_in_the_searched_views_only() {
    let p = open(TWO).await;
    let page = run(&SearchService::new(), &p, SearchRequest::new("rot")).await.expect("page");
    assert_eq!(labels(&page), ["Open", "Other"]);
    assert!(page.notices.is_empty());

    let view = slugs(&p.db).await[2].clone();
    let mut request = SearchRequest::new("rot");
    request.views = [view].into();
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(labels(&page), ["Other"]);
}

#[tokio::test]
async fn a_search_covers_only_the_published_views() {
    let assets = published(TWO, true);
    let first = slugs(
        &ReadModel::open(&assets.path().join("0001.sqlite"), JournalMode::Rollback)
            .await
            .expect("open"),
    )
    .await
    .remove(0);
    support::set_published_views(&assets.path().join("0001.sqlite"), &[first.as_str()]);
    let state = crate::support::state(assets.path(), project_labels(), Default::default())
        .await
        .expect("state");
    let target = state.search("0001").expect("search available");
    let p = Published { _assets: assets, db: target.db, project: target.project };
    let service = SearchService::new();

    // `gruen` occurs only in the unpublished view.
    let page = run(&service, &p, SearchRequest::new("gruen")).await.expect("page");
    assert!(labels(&page).is_empty());

    let page = run(&service, &p, SearchRequest::new("rot")).await.expect("page");
    assert_eq!(labels(&page), ["Open"]);
}

#[tokio::test]
async fn a_search_of_a_requested_view_covers_only_that_view() {
    let p = open(TWO).await;
    let mut request = SearchRequest::new("rot");
    request.views = [slugs(&p.db).await[0].clone()].into();
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(labels(&page), ["Open"]);

    // `gruen` occurs only in the other view.
    let mut request = SearchRequest::new("gruen");
    request.views = [slugs(&p.db).await[0].clone()].into();
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert!(labels(&page).is_empty());
}

#[tokio::test]
async fn an_empty_query_runs_no_search_but_takes_a_slot_for_its_options() {
    let p = open(TWO).await;
    let page = run(&SearchService::new(), &p, SearchRequest::new("  ")).await.expect("page");
    assert_eq!(page.state, SearchState::NoQuery);
    let full = SearchService::with_capacity(0);
    let page = run(&full, &p, SearchRequest::new("  ")).await;
    assert_eq!(page, Err(SearchFailure::Busy));
}

#[tokio::test]
async fn query_words_render_their_wildcard_stars() {
    let p = open(TWO).await;
    let words = |q: &str| p.project.query_words(&SearchRequest::new(q));
    assert_eq!(words("*abc*"), ["*abc*"]);
    assert_eq!(words("*abc"), ["*abc"]);
    assert_eq!(words("abc*"), ["abc*"]);
}

#[tokio::test]
async fn blocked_and_url_notices_reach_the_page() {
    let p = open(TWO).await;
    let request = SearchRequest::new("a*");
    let page = p.project.clone();
    let page = SearchService::new()
        .run(
            p.db.clone(),
            page,
            request,
            vec![UrlNotice::WithoutTarget("page")],
            Instant::now(),
        )
        .await
        .expect("page");
    assert_eq!(
        page.state,
        SearchState::Blocked(Notice::WildcardTooShort { kind: Wildcard::Prefix, min: 2 })
    );
    assert_eq!(page.notices, [PageNotice::Url(UrlNotice::WithoutTarget("page"))]);
}

#[tokio::test]
async fn a_search_waits_for_a_slot_and_is_busy_past_the_budget() {
    let p = open(TWO).await;
    let service = SearchService::with_capacity(1);

    let held = service.permits().clone().acquire_owned().await.expect("slot");
    let waiting = {
        let (service, db, project) = (service.clone(), p.db.clone(), p.project.clone());
        tokio::spawn(async move {
            service
                .run(db, project, SearchRequest::new("rot"), Vec::new(), Instant::now())
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    drop(held);
    let page = waiting.await.expect("join").expect("page");
    assert_eq!(labels(&page), ["Open", "Other"]);

    let _held = service.permits().clone().acquire_owned().await.expect("slot");
    let started = Instant::now();
    let arrived = started - BUDGET + Duration::from_millis(150);
    let busy = service
        .run(p.db.clone(), p.project.clone(), SearchRequest::new("rot"), Vec::new(), arrived)
        .await;
    assert_eq!(busy, Err(SearchFailure::Busy));
    assert!(started.elapsed() < Duration::from_millis(1000));
}

#[tokio::test]
async fn availability_follows_the_index_and_the_searched_published_views() {
    let no_index = published(TWO, false);
    let state = crate::support::state(no_index.path(), project_labels(), Default::default())
        .await
        .expect("state");
    assert!(state.ready(&support::shortcode("0001")).is_some());
    assert!(state.search("0001").is_none());

    // Every view excluded after the build.
    let work = TempDir::new().expect("tempdir");
    live(work.path(), &[("A", "<p>rot</p>", &[])], "", true);
    let mut writer = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    writer
        .with_lifecycle_tx(|tx| {
            Ok(tx.conn().execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (1, 'search.exclude', 'true')",
                [],
            )?)
        })
        .expect("exclude");
    writer.close().expect("close");
    let all_excluded = support::publish_all(work.path(), &support::shortcode("0001"));
    let state = crate::support::state(all_excluded.path(), project_labels(), Default::default())
        .await
        .expect("state");
    assert!(state.ready(&support::shortcode("0001")).is_some());
    assert!(state.search("0001").is_none());

    let assets = published(TWO, true);
    let slug = async |n: usize| {
        let db = ReadModel::open(&assets.path().join("0001.sqlite"), JournalMode::Rollback)
            .await
            .expect("open");
        slugs(&db).await[n].clone()
    };
    let hidden = slug(1).await;
    let restricted = async |names: Vec<&str>| {
        support::set_published_views(&assets.path().join("0001.sqlite"), &names);
        crate::support::state(assets.path(), project_labels(), Default::default())
            .await
            .expect("state")
            .search("0001")
            .is_some()
    };
    assert!(!restricted(vec![hidden.as_str()]).await);
    assert!(!restricted(vec!["nowhere"]).await);
    assert!(restricted(vec![hidden.as_str(), slug(2).await.as_str()]).await);

    // A view driven by a driving file is searched: a project that
    // publishes only it has search.
    let work = TempDir::new().expect("tempdir");
    live(
        work.path(),
        &[
            ("A", "<p>rot</p>", &[]),
            (
                "Driven",
                r#"<p xml:id="p1">rot</p>"#,
                &[("view.display_unit_kind", "file_driven")],
            ),
        ],
        "",
        false,
    );
    let mut writer = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    writer
        .with_lifecycle_tx(|tx| driving_file::load(tx.conn(), ViewId(2), "d.xml", DRIVING_ONE_WINDOW))
        .expect("load driving file");
    search_index::build(&mut writer, |_| {}).expect("build");
    writer.close().expect("close");
    let driven = support::publish_all(work.path(), &support::shortcode("0001"));
    let db = ReadModel::open(&driven.path().join("0001.sqlite"), JournalMode::Rollback)
        .await
        .expect("open");
    let slugs = slugs(&db).await;
    let search = async |names: Vec<&str>| {
        support::set_published_views(&driven.path().join("0001.sqlite"), &names);
        crate::support::state(driven.path(), project_labels(), Default::default())
            .await
            .expect("state")
            .search("0001")
            .is_some()
    };
    assert!(search(vec![slugs[0].as_str()]).await);
    assert!(search(vec![slugs[1].as_str()]).await);

    // No view published: no search, whatever the DB holds.
    support::set_published_views(&assets.path().join("0001.sqlite"), &[]);
    let state = crate::support::state(assets.path(), project_labels(), Default::default())
        .await
        .expect("state");
    assert!(state.search("0001").is_none());
}

#[tokio::test]
async fn an_index_of_another_engine_version_leaves_the_project_without_search() {
    let work = TempDir::new().expect("tempdir");
    live(work.path(), &[("A", "<p>rot</p>", &[])], "", true);
    let live_db = work.path().join(".tei-ir.sqlite");
    rusqlite::Connection::open(&live_db)
        .expect("open")
        .execute("UPDATE search_index_meta SET engine_version = 0", [])
        .expect("older engine");
    let assets = support::publish_all(work.path(), &support::shortcode("0001"));
    let state = crate::support::state(assets.path(), project_labels(), Default::default())
        .await
        .expect("state");
    assert!(state.ready(&support::shortcode("0001")).is_some());
    assert!(state.search("0001").is_none());
}

#[tokio::test]
async fn an_unknown_view_or_set_is_ignored_and_reported() {
    let p = open(TWO).await;
    let service = SearchService::new();
    let slugs = slugs(&p.db).await;

    let mut request = SearchRequest::new("rot");
    request.views = ["nowhere".to_string()].into();
    let page = run(&service, &p, request).await.expect("page");
    assert!(page.request.views.is_empty());
    assert_eq!(page.notices, [PageNotice::ViewNotSearched("nowhere".into())]);
    assert_eq!(labels(&page), ["Open", "Other"]);

    // The excluded view is not a searched view.
    let mut request = SearchRequest::new("rot");
    request.views = [slugs[1].clone()].into();
    let page = run(&service, &p, request).await.expect("page");
    assert_eq!(page.notices, [PageNotice::ViewNotSearched(slugs[1].clone())]);

    let mut request = SearchRequest::new("rot");
    request.target = Some(TargetRequest { page: NonZeroU32::new(3), ..TargetRequest::new(None, "nope") });
    let page = run(&service, &p, request).await.expect("page");
    assert_eq!(page.request.target, None);
    assert_eq!(page.notices, [PageNotice::ListingNotFound("nope".into())]);

    // `chapters` belongs to the first view only.
    for (view, valid) in [(None, true), (Some(&slugs[0]), true), (Some(&slugs[2]), false)] {
        let mut request = SearchRequest::new("rot");
        request.target = Some(TargetRequest::new(view.map(String::as_str), "chapters"));
        let page = run(&service, &p, request).await.expect("page");
        assert_eq!(page.request.target.is_some(), valid, "{view:?}");
    }

    let mut request = SearchRequest::new("rot");
    request.target = Some(TargetRequest::new(Some(&slugs[2]), UNITS));
    let page = run(&service, &p, request).await.expect("page");
    assert!(page.notices.is_empty());
    assert_eq!(page.request.target.unwrap().listing, UNITS);

    // A target outside the View selection is kept: its listing has no
    // entry among the selected views, so the page is their overview.
    let mut request = SearchRequest::new("rot");
    request.views = [slugs[0].clone()].into();
    request.target = Some(TargetRequest::new(Some(&slugs[2]), UNITS));
    let page = run(&service, &p, request).await.expect("page");
    assert!(page.notices.is_empty());
    assert!(page.request.target.is_some());
    assert_eq!(labels(&page), ["Open"]);

    // A notice carries a slug cut as a URL notice carries a value.
    let long = "a".repeat(100);
    let mut request = SearchRequest::new("rot");
    request.views = [long.clone()].into();
    request.target = Some(TargetRequest::new(None, &long));
    let page = run(&service, &p, request).await.expect("page");
    assert_eq!(
        page.notices,
        [
            PageNotice::ViewNotSearched("a".repeat(32)),
            PageNotice::ListingNotFound("a".repeat(32))
        ]
    );

    // A view named by `view` and `in` is reported once.
    let mut request = SearchRequest::new("rot");
    request.views = ["nowhere".to_string()].into();
    request.target = Some(TargetRequest::new(Some("nowhere"), UNITS));
    let page = run(&service, &p, request).await.expect("page");
    assert_eq!(page.notices, [PageNotice::ViewNotSearched("nowhere".into())]);

    // A target in a view that is not searched goes with its pages.
    let mut request = SearchRequest::new("rot");
    request.target = Some(TargetRequest {
        page: NonZeroU32::new(2),
        ..TargetRequest::new(Some(&slugs[1]), UNITS)
    });
    let page = run(&service, &p, request).await.expect("page");
    assert_eq!(page.request.target, None);
    assert_eq!(page.notices, [PageNotice::ViewNotSearched(slugs[1].clone())]);

    // The first view has a configured set, so no unit listing.
    let mut request = SearchRequest::new("rot");
    request.target = Some(TargetRequest {
        page: NonZeroU32::new(2),
        ..TargetRequest::new(Some(&slugs[0]), UNITS)
    });
    let page = run(&service, &p, request).await.expect("page");
    assert_eq!(page.request.target, None);
    assert_eq!(page.notices, [PageNotice::ListingNotFound(UNITS.into())]);
}

#[tokio::test]
async fn a_bookmark_still_runs_after_a_republish() {
    let before = open(TWO).await;
    let mut bookmark = SearchRequest::new("rot");
    bookmark.target = Some(TargetRequest {
        page: NonZeroU32::new(2),
        ..TargetRequest::new(None, "chapters")
    });
    let service = SearchService::new();
    run(&service, &before, bookmark.clone()).await.expect("before");

    let after = open(&[("Open", "<p>rot gelb</p>", &[]), ("Other", "<p>blau</p>", &[])]).await;
    let page = run(&service, &after, bookmark).await.expect("after");
    assert_eq!(page.notices, [PageNotice::ListingNotFound("chapters".into())]);
    assert_eq!(labels(&page), ["Open"]);
}

#[tokio::test]
async fn a_published_snapshot_opens_immutable_and_keeps_temp_in_memory() {
    let assets = published(TWO, true);
    let snapshot = ReadModel::open(&assets.path().join("0001.sqlite"), JournalMode::Rollback)
        .await
        .expect("open");
    assert!(snapshot.is_immutable());
    let temp_store = snapshot
        .with_read_conn(|c| Ok(c.query_row("PRAGMA temp_store", [], |r| r.get::<_, i64>(0))?))
        .await
        .expect("pragma");
    assert_eq!(temp_store, 2);

    let work = TempDir::new().expect("tempdir");
    live(work.path(), TWO, "", true);
    let wal = ReadModel::open(&work.path().join(".tei-ir.sqlite"), JournalMode::Wal)
        .await
        .expect("open");
    assert!(!wal.is_immutable());
}

#[tokio::test]
async fn a_path_with_special_characters_opens_immutable() {
    let assets = published(TWO, true);
    let odd = assets.path().join("p?r#o%j é");
    std::fs::create_dir_all(&odd).expect("mkdir");
    std::fs::copy(assets.path().join("0001.sqlite"), odd.with_extension("sqlite")).expect("copy");
    let db = ReadModel::open(&odd.with_extension("sqlite"), JournalMode::Rollback)
        .await
        .expect("open");
    assert!(db.is_immutable());
    assert_eq!(slugs(&db).await.len(), 3);
}

async fn marks(
    p: &Published,
    landing: Landing,
    slug: &str,
    position: usize,
) -> Result<Option<LandingMarks>, SearchFailure> {
    SearchService::new()
        .landing(
            p.db.clone(),
            p.project.clone(),
            landing,
            LandingAt {
                view: slug,
                position,
                params: RequestParams::default(),
                arrived: Instant::now(),
            },
        )
        .await
}

fn landing_of(p: &Published, q: &str, hit: Option<Hit>) -> Landing {
    Landing {
        request: SearchRequest::new(q),
        build: Some(p.project.build.clone()),
        hit,
    }
}

#[tokio::test]
async fn a_landing_marks_the_unit_of_the_path_view_under_the_current_build() {
    let p = open(TWO).await;
    let slugs = slugs(&p.db).await;
    let found = marks(&p, landing_of(&p, "rot", None), &slugs[0], 0)
        .await
        .expect("landing")
        .expect("marks");
    assert_eq!(found.occurrences.len(), 1);
    assert!(!found.requested);

    // The hit selects; the `view` parameter does not pick the view.
    let hit = found.occurrences[0].occurrence;
    let mut landing = landing_of(
        &p,
        "rot",
        Some(Hit {
            row: hit.row_id,
            first: hit.first as u32,
            last: hit.last as u32,
        }),
    );
    landing.request.views = [slugs[2].clone()].into();
    let selected = marks(&p, landing, &slugs[0], 0).await.expect("landing").expect("marks");
    assert!(selected.requested);

    // A stale or missing build, a view that is not searched or not there,
    // an empty query and a position past the units mark nothing.
    let stale = Landing {
        build: Some(Build::of("ffffffffffffffff").expect("build")),
        ..landing_of(&p, "rot", None)
    };
    assert_eq!(marks(&p, stale, &slugs[0], 0).await, Ok(None));
    let missing = Landing { build: None, ..landing_of(&p, "rot", None) };
    assert_eq!(marks(&p, missing, &slugs[0], 0).await, Ok(None));
    assert_eq!(marks(&p, landing_of(&p, "rot", None), &slugs[1], 0).await, Ok(None));
    assert_eq!(marks(&p, landing_of(&p, "rot", None), "nowhere", 0).await, Ok(None));
    assert_eq!(marks(&p, landing_of(&p, "rot", None), &slugs[0], 1).await, Ok(None));
    assert_eq!(marks(&p, landing_of(&p, "gruen", None), &slugs[0], 0).await, Ok(None));
}

#[tokio::test]
async fn a_landing_that_runs_nothing_takes_no_permit() {
    let p = open(TWO).await;
    let service = SearchService::with_capacity(0);
    let slug = slugs(&p.db).await[0].clone();
    for landing in [
        Landing { build: None, ..landing_of(&p, "rot", None) },
        landing_of(&p, "  ", None),
    ] {
        let found = service
            .landing(
                p.db.clone(),
                p.project.clone(),
                landing,
                LandingAt {
                    view: &slug,
                    position: 0,
                    params: RequestParams::default(),
                    arrived: Instant::now(),
                },
            )
            .await;
        assert_eq!(found, Ok(None));
    }
}

#[tokio::test]
async fn a_listing_without_a_view_is_shown_alone_in_the_first_view_where_it_has_an_entry() {
    // Both views list `chapters`; the first holds both words, but in
    // different chapters.
    let p = open(&[
        ("First", "<p>rot</p><p>gelb</p>", &[("search.result_sets", CHAPTERS)]),
        ("Second", "<p>rot gelb</p>", &[("search.result_sets", CHAPTERS)]),
        ("Units", "<p>rot gelb</p>", &[]),
    ])
    .await;
    let service = SearchService::new();
    let found = |page: SearchPage| match page.state {
        SearchState::Found { results, .. } => results,
        other => panic!("{other:?}"),
    };
    let mut request = SearchRequest::new("rot gelb");
    request.target = Some(TargetRequest::new(None, "chapters"));
    let results = found(run(&service, &p, request).await.expect("page"));
    assert_eq!(results.unknown_target, None);
    let labels: Vec<&str> = results.views.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["Second"]);
    let Content::Entries(entries) = &results.views[0].listings[0].content else {
        panic!("a plain listing");
    };
    assert!(entries.page.is_some(), "the listing is shown on its own");

    // The unit listing of the view without configured sets.
    let mut request = SearchRequest::new("rot gelb");
    request.target = Some(TargetRequest::new(None, UNITS));
    let results = found(run(&service, &p, request).await.expect("page"));
    let labels: Vec<&str> = results.views.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["Units"]);

    // The requested view has no entry of the listing: the overview of the
    // view, without a report.
    let first = found(run(&service, &p, SearchRequest::new("rot")).await.expect("page")).views[0]
        .slug
        .clone();
    let mut request = SearchRequest::new("rot gelb");
    request.views = [first.clone()].into();
    request.target = Some(TargetRequest {
        page: NonZeroU32::new(2),
        ..TargetRequest::new(Some(&first), "chapters")
    });
    let page = run(&service, &p, request).await.expect("page");
    assert!(page.notices.is_empty());
    let results = found(page);
    assert_eq!(results.unknown_target, None);
    assert!(results.views.is_empty());
}

/// A grouping-only dimension first, so that filters and dimensions differ
/// in position.
const DIMENSIONS: &str = r#"[
    {"id":"hand","name":"Hand","element":"hi","label":{"attribute":"n"},"filter":false},
    {"id":"wit","name":"Witness","element":"div","attr":{"name":"type","equals":"wit"},
     "label":{"attribute":"n"},"filter":true},
    {"id":"book","name":"Book","element":"div","attr":{"name":"type","equals":"book"},
     "label":{"attribute":"n"},"filter":true}]"#;

const VERSES: &str = r#"[{"id":"verses","name":"Verses","element":"ab",
    "attr":{"name":"type","equals":"verse"},"label":{"attribute":"n"},"grouping":"wit"}]"#;

/// A Bibles-shaped view — 1553 with Genesis and Exodus, 1726 with Genesis
/// only — and a second view of notes.
async fn bibles() -> Published {
    let verse = |n: &str| format!(r#"<ab type="verse" n="{n}">ojo</ab>"#);
    let book = |n: &str, verses: &[&str]| {
        let verses: String = verses.iter().map(|v| verse(v)).collect();
        format!(r#"<div type="book" n="{n}">{verses}</div>"#)
    };
    let body = format!(
        r#"<div type="wit" n="1553">{}{}</div><div type="wit" n="1726">{}</div>"#,
        book("GEN", &["G1.a", "G2.a"]),
        book("EXO", &["E1.a"]),
        book("GEN", &["G1.b"]),
    );
    let reading: &[(&str, &str)] = &[("search.result_sets", VERSES)];
    open_with(
        &[
            ("Reading text", body.as_str(), reading),
            ("Notes", "<p>ojo nota</p>", &[]),
        ],
        DIMENSIONS,
        None,
    )
    .await
}

fn filtered(q: &str, filters: &[(&str, &str)]) -> SearchRequest {
    let mut request = SearchRequest::new(q);
    for (id, value) in filters {
        request = request.toggle_filter(id, value);
    }
    request
}

/// Per offered option of filter `id` (its offered values in order),
/// whether it is available.
fn options(p: &Published, page: &SearchPage, id: &str) -> Vec<(String, bool)> {
    let offered = p.project.offered_filters(&page.request);
    let filter = offered.iter().find(|f| f.dimension.id.as_str() == id).expect("a filter");
    let options = page
        .availability
        .dimensions
        .iter()
        .find(|o| o.dimension.as_str() == id)
        .expect("its options");
    filter
        .offered_values()
        .into_iter()
        .map(|(i, v)| (v.value.clone(), options.available[i]))
        .collect()
}

fn found(page: &SearchPage) -> &datei_store_build::ir::search_query::Results {
    match &page.state {
        SearchState::Found { results, .. } => results,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_selection_leaves_unavailable_what_does_not_co_occur_with_it() {
    let p = bibles().await;
    let service = SearchService::new();
    let page = run(&service, &p, filtered("ojo", &[("wit", "1726")])).await.expect("page");
    assert!(page.notices.is_empty(), "{:?}", page.notices);
    // The filters only, in configured order.
    let ids: Vec<&str> = page.availability.dimensions.iter().map(|o| o.dimension.as_str()).collect();
    assert_eq!(ids, ["wit", "book"]);
    assert_eq!(options(&p, &page, "book"), [("GEN".into(), true), ("EXO".into(), false)]);
    // Its own options stay open; the notes view holds no witness.
    assert_eq!(options(&p, &page, "wit"), [("1553".into(), true), ("1726".into(), true)]);
    assert_eq!(page.availability.views, [true, false]);
    // Only 1726 is searched: its one verse, under its witness.
    let results = found(&page);
    assert_eq!(results.views.len(), 1);
    assert_eq!(results.views[0].listings[0].total, 1);

    let page = run(&service, &p, filtered("ojo", &[("book", "EXO")])).await.expect("page");
    assert_eq!(options(&p, &page, "wit"), [("1553".into(), true), ("1726".into(), false)]);

    // Without a query, the filters are offered as they stand.
    let page = run(&service, &p, filtered("", &[("wit", "1726")])).await.expect("page");
    assert_eq!(page.state, SearchState::NoQuery);
    assert_eq!(options(&p, &page, "book")[1], ("EXO".into(), false));
}

#[tokio::test]
async fn a_contradictory_selection_is_kept_unavailable_and_finds_nothing() {
    let p = bibles().await;
    let request = filtered("ojo", &[("wit", "1726"), ("book", "EXO")]);
    let page = run(&SearchService::new(), &p, request.clone()).await.expect("page");
    assert!(page.notices.is_empty());
    assert_eq!(page.request.filters, request.filters);
    assert_eq!(options(&p, &page, "wit")[1], ("1726".into(), false));
    assert_eq!(options(&p, &page, "book")[1], ("EXO".into(), false));
    assert!(found(&page).views.is_empty());
}

#[tokio::test]
async fn the_view_filter_is_none_when_it_selects_every_view_or_the_only_one_and_restricts_otherwise() {
    let p = bibles().await;
    let views = slugs(&p.db).await;
    let service = SearchService::new();
    let all = filtered("ojo", &[("view", &views[0]), ("view", &views[1])]);
    let page = run(&service, &p, all).await.expect("page");
    assert!(page.request.views.is_empty());
    assert_eq!(found(&page).views.len(), 2);
    let one = filtered("ojo", &[("view", &views[1])]);
    let page = run(&service, &p, one).await.expect("page");
    assert_eq!(page.request.views.len(), 1);
    assert_eq!(found(&page).views.len(), 1);
    // A selected view keeps the others' options to its files.
    assert_eq!(options(&p, &page, "wit"), [("1553".into(), false), ("1726".into(), false)]);

    let single = open(SINGLE).await;
    let only = slugs(&single.db).await[0].clone();
    let page = run(&service, &single, filtered("rot", &[("view", &only)])).await.expect("page");
    assert!(page.request.views.is_empty());
    assert!(page.notices.is_empty());
}

const SINGLE: &[ViewDef] = &[("Only", "<p>rot</p>", &[])];

#[tokio::test]
async fn unknown_filters_values_listings_and_groups_are_reported_and_the_rest_runs() {
    let p = bibles().await;
    let slugs = slugs(&p.db).await;
    let mut request = filtered("ojo", &[("wit", "1553"), ("wit", "1600"), ("nope", "x"), ("hand", "a")])
        .show_group(&slugs[0], "verses", "Nowhere");
    request.target.as_mut().unwrap().page = NonZeroU32::new(2);
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(
        page.notices,
        [
            // A grouping-only dimension is no filter.
            PageNotice::FilterUnknown("hand".into()),
            PageNotice::FilterUnknown("nope".into()),
            PageNotice::FilterValueUnknown { filter: "wit".into(), value: "1600".into() },
            PageNotice::GroupNotFound("Nowhere".into()),
        ]
    );
    // The rest ran: the witness filter and the listing on its own.
    assert_eq!(page.request.filters.keys().collect::<Vec<_>>(), ["wit"]);
    let t = page.request.target.as_ref().expect("the listing is kept");
    assert_eq!((t.group.as_deref(), t.page), (None, None));
    let results = found(&page);
    assert_eq!(results.views.len(), 1);
    let listing = &results.views[0].listings[0];
    assert_eq!(listing.total, 3);
    let Content::Groups(groups) = &listing.content else {
        panic!("grouped by witness");
    };
    assert_eq!(groups.items.len(), 1, "only 1553 is selected");

    let mut request = SearchRequest::new("ojo");
    request.target = Some(TargetRequest::new(Some(&slugs[0]), "nope"));
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(page.notices, [PageNotice::ListingNotFound("nope".into())]);
}

#[tokio::test]
async fn a_partial_view_selection_is_kept() {
    let p = open(&[
        ("A", "<p>rot</p>", &[]),
        ("B", "<p>rot</p>", &[]),
        ("C", "<p>rot</p>", &[]),
    ])
    .await;
    let views = slugs(&p.db).await;
    let request = filtered("rot", &[("view", &views[0]), ("view", &views[2])]);
    let page = run(&SearchService::new(), &p, request.clone()).await.expect("page");
    assert_eq!(page.request.views, request.views);
    assert_eq!(page.availability.views, [true, true, true]);
    let labels: Vec<&str> = found(&page).views.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["A", "C"]);
}

#[tokio::test]
async fn a_filter_without_values_offers_nothing_and_a_value_only_in_an_unpublished_view_is_unknown() {
    let dimensions = r#"[
        {"id":"wit","name":"Witness","element":"div","attr":{"name":"type","equals":"wit"},
         "label":{"attribute":"n"},"filter":true},
        {"id":"lang","name":"Language","element":"foreign","label":{"attribute":"n"},
         "filter":true}]"#;
    let defs: &[ViewDef] = &[
        ("A", r#"<div type="wit" n="1553"><p>ojo</p></div>"#, &[]),
        ("B", r#"<div type="wit" n="1726"><p>ojo</p></div>"#, &[]),
    ];
    let all = open_with(defs, dimensions, None).await;
    let a = slugs(&all.db).await[0].clone();
    let p = open_with(defs, dimensions, Some(vec![a.as_str()])).await;
    let page = run(&SearchService::new(), &p, filtered("ojo", &[("wit", "1726"), ("lang", "x")]))
        .await
        .expect("page");
    assert_eq!(
        page.notices,
        [
            PageNotice::FilterValueUnknown { filter: "lang".into(), value: "x".into() },
            PageNotice::FilterValueUnknown { filter: "wit".into(), value: "1726".into() },
        ]
    );
    assert!(page.request.filters.is_empty());
    assert_eq!(options(&p, &page, "lang"), []);
    assert_eq!(options(&p, &page, "wit"), [("1553".into(), true)]);
    // One published view: one View option.
    assert_eq!(page.availability.views, [true]);
    assert_eq!(page.availability.views.len(), all.project.views.len() - 1);
}

#[tokio::test]
async fn a_view_and_or_selections_restrict_jointly_through_the_service() {
    let p = bibles().await;
    let views = slugs(&p.db).await;
    let service = SearchService::new();
    // The notes view with a witness: nothing kept, nothing found.
    let page = run(&service, &p, filtered("ojo", &[("view", &views[1]), ("wit", "1553")]))
        .await
        .expect("page");
    assert!(found(&page).views.is_empty());
    assert_eq!(page.availability.views, [true, false]);
    // Both witnesses (OR) with Exodus: Exodus stays open, 1726 does not.
    let page = run(
        &service,
        &p,
        filtered("ojo", &[("wit", "1553"), ("wit", "1726"), ("book", "EXO")]),
    )
    .await
    .expect("page");
    assert_eq!(options(&p, &page, "book"), [("GEN".into(), true), ("EXO".into(), true)]);
    assert_eq!(options(&p, &page, "wit"), [("1553".into(), true), ("1726".into(), false)]);
    assert_eq!(found(&page).views[0].listings[0].total, 1);
}

#[tokio::test]
async fn the_group_of_no_value_asked_of_a_plain_listing_is_reported() {
    let p = open(TWO).await;
    let open_view = slugs(&p.db).await[0].clone();
    let request = SearchRequest::new("rot").show_group(&open_view, "chapters", "");
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(page.notices, [PageNotice::GroupNotFound(String::new())]);
    let t = page.request.target.expect("the listing is kept");
    assert_eq!((t.listing.as_str(), t.group), ("chapters", None));
}

mod page_model {
    use datei_store_build::ir::search_query::{CappedWord, Case, Form, Results};
    use datei_web::presenter::search_page::{page_model, FilterModel, NoticeModel, OptionModel, PageState};

    use super::*;

    fn option(value: &str, selected: bool, available: bool, href: Option<&str>) -> OptionModel {
        OptionModel {
            value: value.into(),
            label: value.into(),
            selected,
            available,
            toggle_href: href.map(String::from),
        }
    }

    #[tokio::test]
    async fn the_filters_of_a_contradictory_request_in_order_with_their_links() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let request = filtered("ojo", &[("wit", "1726"), ("book", "EXO")]);
        let page = run(&SearchService::new(), &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert_eq!(model.state, PageState::Found);
        let ids: Vec<&str> = model.filters.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["view", "wit", "book"]);
        let base = "/0001/search?v=1&q=ojo";
        let view = FilterModel {
            id: "view".into(),
            name: "View".into(),
            options: vec![
                // The witness and the book keep nothing together, in any
                // view: no view is available, none has a link.
                OptionModel {
                    label: "Reading text".into(),
                    ..option(&views[0], false, false, None)
                },
                OptionModel {
                    label: "Notes".into(),
                    ..option(&views[1], false, false, None)
                },
            ],
            clear_href: None,
            open: None,
            toggle_href: format!("{base}&closed=view&f.book=EXO&f.wit=1726"),
        };
        assert_eq!(model.filters[0], view);
        // 1726 and Exodus exclude each other: both selected, both
        // unavailable, both with a link to switch them off.
        assert_eq!(
            model.filters[1],
            FilterModel {
                id: "wit".into(),
                name: "Witness".into(),
                options: vec![
                    option("1553", false, true, Some(&format!("{base}&f.book=EXO&f.wit=1553&f.wit=1726"))),
                    option("1726", true, false, Some(&format!("{base}&f.book=EXO"))),
                ],
                clear_href: Some(format!("{base}&f.book=EXO")),
                open: None,
                toggle_href: format!("{base}&closed=wit&f.book=EXO&f.wit=1726"),
            }
        );
        assert_eq!(
            model.filters[2].options[1],
            option("EXO", true, false, Some(&format!("{base}&f.wit=1726")))
        );
    }

    #[tokio::test]
    async fn a_link_selecting_every_view_is_the_url_without_a_view() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let page = run(&SearchService::new(), &p, filtered("ojo", &[("view", &views[0])]))
            .await
            .expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let notes = &model.filters[0].options[1];
        assert_eq!(notes.toggle_href.as_deref(), Some("/0001/search?v=1&q=ojo"));
    }

    #[tokio::test]
    async fn filter_links_on_a_group_keep_it_from_its_first_page_and_an_emptied_group_shows_its_listing() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let mut request = SearchRequest::new("ojo")
            .show_all(&views[0], "verses")
            .on_groups_page(1)
            .show_group(&views[0], "verses", "1726");
        request.target.as_mut().unwrap().page = NonZeroU32::new(2);
        let service = SearchService::new();
        let page = run(&service, &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let exodus = &model.filters[2].options[1];
        let href = exodus.toggle_href.clone().expect("Exodus is available");
        let query = href.split_once('?').unwrap().1;
        let (next, notices) = SearchRequest::parse(query);
        assert!(notices.is_empty());
        let t = next.target.clone().unwrap();
        assert_eq!((t.group.as_deref(), t.page), (Some("1726"), None));
        // 1726 has no Exodus: the listing's groups, without a notice.
        let page = run(&service, &p, next).await.expect("page");
        assert!(page.notices.is_empty(), "{:?}", page.notices);
        let listing = &found(&page).views[0].listings[0];
        let Content::Groups(groups) = &listing.content else {
            panic!("grouped");
        };
        let g = groups.page.as_ref().expect("the listing's page of groups");
        assert_eq!(g.number, 1);
        let shown: Vec<_> = groups
            .items
            .iter()
            .map(|g| g.value.as_ref().map(|v| v.value.as_str()))
            .collect();
        assert_eq!(shown, [Some("1553")], "the only witness with Exodus");
        assert!(model.filters[2].clear_href.is_none(), "nothing in Book yet");
    }

    #[tokio::test]
    async fn the_query_switches_and_notices_as_the_page_shows_them() {
        let p = bibles().await;
        let mut request = SearchRequest::new("a*");
        request.form = Form::Diplomatic;
        let notices = vec![
            UrlNotice::WithoutTarget("page"),
            UrlNotice::WithoutTarget("gpage"),
            UrlNotice::InvalidFilter("f.Wit".into()),
        ];
        let page = SearchService::new()
            .run(p.db.clone(), p.project.clone(), request, notices, Instant::now())
            .await
            .expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert_eq!(model.state, PageState::Blocked);
        assert_eq!(model.query.form, Form::Diplomatic);
        assert_eq!(model.query.case, Case::Insensitive);
        assert!(!model.query.fuzzy.value && !model.query.fuzzy.effective);
        assert_eq!(
            model.notices,
            [
                NoticeModel::PageWithoutTarget,
                NoticeModel::FilterUnknown { id: "Wit".into() },
                NoticeModel::WildcardTooShort { kind: Wildcard::Prefix, min: 2 },
            ]
        );
        // Without a query the filters are offered, every option available.
        let page = run(&SearchService::new(), &p, SearchRequest::new("")).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert_eq!(model.state, PageState::NoQuery);
        assert!(model
            .filters
            .iter()
            .flat_map(|f| &f.options)
            .all(|o| o.available && o.toggle_href.is_some()));
    }

    #[tokio::test]
    async fn an_incomplete_word_is_named_as_typed() {
        let p = bibles().await;
        let page = run(&SearchService::new(), &p, SearchRequest::new("ojo \"sí ojo\" ge*"))
            .await
            .expect("page");
        let found = SearchPage {
            state: SearchState::Found {
                notices: Vec::new(),
                results: Results {
                    views: Vec::new(),
                    capped: vec![
                        CappedWord { word: 1, matched: 1_200, used: 1_000 },
                        CappedWord { word: 2, matched: 1_100, used: 1_000 },
                    ],
                    unknown_target: None,
                },
            },
            ..page
        };
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &found);
        let words: Vec<&str> = model.incomplete.iter().map(|w| w.word.as_str()).collect();
        assert_eq!(words, ["sí ojo", "ge*"]);
        assert_eq!((model.incomplete[0].matched, model.incomplete[0].used), (1_200, 1_000));
    }

    #[tokio::test]
    async fn a_single_view_project_offers_no_view_filter() {
        let p = open(SINGLE).await;
        let page = run(&SearchService::new(), &p, SearchRequest::new("rot")).await.expect("page");
        assert!(page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page)
            .filters
            .is_empty());
    }

    #[tokio::test]
    async fn typo_tolerance_cannot_apply_in_diplomatic_form_first_then_case_sensitive_search() {
        let p = open(SINGLE).await;
        let service = SearchService::new();
        for (form, case, fuzzy, expected) in [
            (Form::Normalized, Case::Insensitive, true, (true, true)),
            (Form::Normalized, Case::Sensitive, true, (true, false)),
            (Form::Diplomatic, Case::Sensitive, true, (true, false)),
            // Switched off, it keeps its value.
            (Form::Diplomatic, Case::Insensitive, false, (false, false)),
        ] {
            let mut request = SearchRequest::new("rot");
            request.form = form;
            request.case = case;
            request.fuzzy = fuzzy;
            let page = run(&service, &p, request).await.expect("page");
            let f = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page)
                .query
                .fuzzy;
            assert_eq!((f.value, f.effective), expected);
        }
    }

    #[tokio::test]
    async fn every_request_notice_reaches_the_model_once_with_the_filters_name() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let mut request = filtered("ojo <b>&", &[("wit", "1600")]).show_group(&views[0], "nope", "x");
        request.views = ["nowhere".to_string()].into();
        let url = vec![
            UrlNotice::UnknownVersion("2".into()),
            UrlNotice::UnknownSyntax("regex".into()),
            UrlNotice::InvalidValue { param: "form", value: "DIPL".into() },
            UrlNotice::QueryTruncated,
            UrlNotice::InvalidFilter("f.nope".into()),
        ];
        let mut url_request = request.clone();
        url_request.filters.insert("nope".into(), ["a".to_string()].into());
        let page = SearchService::new()
            .run(p.db.clone(), p.project.clone(), url_request, url, Instant::now())
            .await
            .expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert_eq!(model.query.q, "ojo <b>&");
        assert_eq!(
            model.notices,
            [
                NoticeModel::UnknownVersion { value: "2".into() },
                NoticeModel::UnknownSyntax { value: "regex".into() },
                NoticeModel::InvalidValue { param: "form", value: "DIPL".into() },
                NoticeModel::QueryTruncated,
                // From the URL and from validation: once.
                NoticeModel::FilterUnknown { id: "nope".into() },
                NoticeModel::FilterValueUnknown {
                    id: "wit".into(),
                    name: "Witness".into(),
                    value: "1600".into()
                },
                NoticeModel::ViewNotSearched { value: "nowhere".into() },
                NoticeModel::ListingNotFound { value: "nope".into() },
                // The query's own, after the request's.
                NoticeModel::SeparatorsNotIndexed { chars: vec!['<', '>', '&'] },
            ]
        );
    }

    #[tokio::test]
    async fn a_group_the_listing_cannot_have_is_reported_by_value() {
        let p = open(TWO).await;
        let open_view = slugs(&p.db).await[0].clone();
        for group in ["", "x"] {
            let request = SearchRequest::new("rot").show_group(&open_view, "chapters", group);
            let page = run(&SearchService::new(), &p, request).await.expect("page");
            let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
            assert_eq!(model.notices, [NoticeModel::GroupNotFound { value: group.into() }]);
        }
    }

    #[tokio::test]
    async fn clear_links_keep_the_target_and_start_it_over() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let request = filtered("ojo", &[("view", &views[0]), ("wit", "1553")])
            .show_all(&views[0], "verses")
            .on_groups_page(2);
        let page = run(&SearchService::new(), &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let target = format!("in={}&set=verses", views[0]);
        assert_eq!(
            model.filters[0].clear_href.as_deref(),
            Some(format!("/0001/search?v=1&q=ojo&{target}&f.wit=1553").as_str())
        );
        assert_eq!(
            model.filters[1].clear_href.as_deref(),
            Some(format!("/0001/search?v=1&q=ojo&{target}&view={}", views[0]).as_str())
        );
    }
}

mod results_model {
    use datei_web::presenter::search_page::{landing_model, page_model, ContentModel, EntryModel};
    use datei_web::presenter::search_url::Landing;

    use super::*;

    /// The query string of `href`, without its fragment.
    fn query_of(href: &str) -> &str {
        let query = href.split_once('?').expect("a query").1;
        query.split_once('#').map_or(query, |(q, _)| q)
    }

    #[tokio::test]
    async fn a_grouped_filtered_result_in_order_with_one_link_per_entry() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let page = run(&SearchService::new(), &p, filtered("ojo", &[("wit", "1553")]))
            .await
            .expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert_eq!(model.results.len(), 1);
        let view = &model.results[0];
        assert_eq!((view.slug.as_str(), view.label.as_str()), (views[0].as_str(), "Reading text"));
        assert_eq!(view.entries_total, Some(3));
        let listing = &view.listings[0];
        assert_eq!(
            (listing.id.as_str(), listing.name.as_str(), listing.unit_listing),
            ("verses", "Verses", false)
        );
        assert_eq!((listing.entries_total, listing.at_least), (3, false));
        let ContentModel::Groups(groups) = &listing.content else {
            panic!("grouped by witness");
        };
        assert_eq!(groups.total, 1);
        let page_of_groups = groups.page.as_ref().expect("a page of groups");
        assert_eq!((page_of_groups.number, page_of_groups.count), (1, 1));
        assert_eq!(
            (page_of_groups.prev_href.as_ref(), page_of_groups.next_href.as_ref()),
            (None, None)
        );
        let group = &groups.items[0];
        assert_eq!((group.dimension_id.as_str(), group.dimension_name.as_str()), ("wit", "Witness"));
        assert_eq!(group.value.as_ref().map(|v| v.label.as_str()), Some("1553"));
        let entries = &group.entries;
        assert_eq!(
            (entries.total, entries.show_all_href.as_ref(), entries.page.as_ref()),
            (3, None, None)
        );
        let labels: Vec<&str> = entries.items.iter().map(|e| e.label.as_deref().unwrap()).collect();
        assert_eq!(labels, ["G1.a", "G2.a", "E1.a"]);
        for EntryModel { other_passage, link, unit_label, snippet, .. } in &entries.items {
            assert!(!other_passage);
            let link = link.as_deref().expect("a link");
            assert!(link.starts_with(&format!("/0001/{}/chunk/0?build=", views[0])), "{link}");
            assert!(link.contains("&f.wit=1553"), "the link carries the filter: {link}");
            assert_eq!(unit_label.as_deref(), Some("Chunk 1"));
            let snippet = snippet.as_ref().expect("a snippet");
            assert_eq!(snippet.marks.len(), 1);
        }
    }

    #[tokio::test]
    async fn show_all_appears_above_ten_and_its_page_leads_back_to_the_overview() {
        let verses: String = (1..=12).map(|i| format!(r#"<ab type="verse" n="V{i:02}">ojo</ab>"#)).collect();
        let sets: &[(&str, &str)] = &[(
            "search.result_sets",
            r#"[{"id":"verses","name":"Verses","element":"ab",
                "attr":{"name":"type","equals":"verse"},"label":{"attribute":"n"}}]"#,
        )];
        let p = open(&[("Text", verses.as_str(), sets)]).await;
        let service = SearchService::new();
        let page = run(&service, &p, SearchRequest::new("ojo")).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Entries(entries) = &model.results[0].listings[0].content else {
            panic!("a plain listing");
        };
        assert_eq!((entries.total, entries.items.len()), (12, 10));
        let show_all = entries.show_all_href.as_deref().expect("more than ten");
        let (request, notices) = SearchRequest::parse(query_of(show_all));
        assert!(notices.is_empty());
        let page = run(&service, &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Entries(entries) = &model.results[0].listings[0].content else {
            panic!("a plain listing");
        };
        assert_eq!(entries.items.len(), 12);
        assert_eq!(entries.show_all_href, None, "shown on its own");
        let own = entries.page.as_ref().expect("a page of entries");
        assert_eq!((own.links.number, own.links.count), (1, 1));
        let (back, _) = SearchRequest::parse(query_of(&own.overview_href));
        assert_eq!(back, SearchRequest::new("ojo"), "the overview");
    }

    #[tokio::test]
    async fn a_landing_from_a_filtered_result_marks_only_what_the_result_counted() {
        let p = bibles().await;
        let views = slugs(&p.db).await;
        let service = SearchService::new();
        let page = run(&service, &p, filtered("ojo", &[("wit", "1726")])).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Groups(groups) = &model.results[0].listings[0].content else {
            panic!("grouped");
        };
        let link = groups.items[0].entries.items[0].link.clone().expect("a link");
        let (path, _) = link.split_once('?').unwrap();
        assert_eq!(path, format!("/0001/{}/chunk/0", views[0]));
        let (landing, notices) = Landing::parse(query_of(&link)).expect("a landing");
        assert!(notices.is_empty(), "{notices:?}");
        let marks = service
            .landing(
                p.db.clone(),
                p.project.clone(),
                landing.clone(),
                LandingAt {
                    view: &views[0],
                    position: 0,
                    params: RequestParams::default(),
                    arrived: Instant::now(),
                },
            )
            .await
            .expect("marks")
            .expect("some");
        // Four `ojo` in the unit; the result counted the one of 1726.
        assert_eq!(marks.occurrences.len(), 1);
        assert!(marks.requested, "the entry's hit");
        let hit = landing.hit.expect("a hit");
        assert_eq!(marks.occurrences[0].occurrence.row_id, hit.row);

        let drawn = landing_model(
            &datei_server::serve::Base::default(),
            "0001",
            &p.project,
            &landing,
            Some(&marks),
        );
        assert_eq!(drawn.marks.len(), 1);
        assert!(drawn.requested);
        // Back to results is the results page the reader came from.
        let (back, _) = SearchRequest::parse(query_of(&drawn.back_to_results_href));
        assert_eq!(back, page.request);
        // Without marks, the page still links back.
        let bare = landing_model(&datei_server::serve::Base::default(), "0001", &p.project, &landing, None);
        assert!(bare.marks.is_empty());
    }

    #[tokio::test]
    async fn groups_page_by_ten_from_the_overview_onto_the_listing_alone() {
        let witnesses: String = (1..=12)
            .map(|w| format!(r#"<div type="wit" n="W{w:02}"><ab type="verse" n="V{w}">ojo</ab></div>"#))
            .collect();
        let sets: &[(&str, &str)] = &[("search.result_sets", VERSES)];
        let p = open_with(&[("Text", witnesses.as_str(), sets)], DIMENSIONS, None).await;
        let slug = slugs(&p.db).await[0].clone();
        let service = SearchService::new();
        let page = run(&service, &p, SearchRequest::new("ojo")).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Groups(groups) = &model.results[0].listings[0].content else {
            panic!("grouped");
        };
        assert_eq!((groups.total, groups.items.len()), (12, 10));
        assert_eq!(groups.overview_href, None, "the overview itself");
        let links = groups.page.as_ref().unwrap();
        assert_eq!((links.number, links.count, links.prev_href.as_ref()), (1, 2, None));
        let next = links.next_href.as_deref().expect("a next page");
        assert_eq!(next, format!("/0001/search?v=1&q=ojo&in={slug}&set=verses&gpage=2"));
        let (request, _) = SearchRequest::parse(query_of(next));
        let page = run(&service, &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Groups(groups) = &model.results[0].listings[0].content else {
            panic!("grouped");
        };
        assert_eq!(groups.items.len(), 2);
        assert_eq!(
            groups.overview_href.as_deref(),
            Some("/0001/search?v=1&q=ojo"),
            "the listing on its own leads back to the overview"
        );
        let links = groups.page.as_ref().unwrap();
        assert_eq!((links.number, links.next_href.as_ref()), (2, None));
        assert_eq!(
            links.prev_href.as_deref(),
            Some(format!("/0001/search?v=1&q=ojo&in={slug}&set=verses").as_str())
        );
    }

    #[tokio::test]
    async fn the_unit_listing_names_its_units_by_their_labels() {
        let p = open(TWO).await;
        let page = run(&SearchService::new(), &p, SearchRequest::new("rot")).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        // "Other" lists its units; "Open" lists chapters (every p).
        let other = &model.results[1].listings[0];
        assert!(other.unit_listing);
        let ContentModel::Entries(entries) = &other.content else {
            panic!("plain");
        };
        let e = &entries.items[0];
        assert_eq!(
            (e.label.as_deref().unwrap(), e.other_passage, e.unit_label.as_ref()),
            ("Chunk 1", false, None)
        );
        assert!(e.link.is_some());
    }

    #[tokio::test]
    async fn an_other_passage_follows_the_entities_named_by_its_unit() {
        let sets: &[(&str, &str)] = &[(
            "search.result_sets",
            r#"[{"id":"verses","name":"Verses","element":"ab",
                "attr":{"name":"type","equals":"verse"},"label":{"attribute":"n"}}]"#,
        )];
        let p = open(&[("Text", r#"<p>ojo suelto</p><ab type="verse" n="V1">ojo</ab>"#, sets)]).await;
        let page = run(&SearchService::new(), &p, SearchRequest::new("ojo")).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Entries(entries) = &model.results[0].listings[0].content else {
            panic!("plain");
        };
        let shown: Vec<(&str, bool)> = entries
            .items
            .iter()
            .map(|e| (e.label.as_deref().unwrap(), e.other_passage))
            .collect();
        assert_eq!(shown, [("V1", false), ("Chunk 1", true)]);
        assert_eq!(entries.items[1].unit_label.as_deref(), Some("Chunk 1"));
    }

    /// `n` witnesses of one verse each, then `loose` verses in no witness.
    fn witnesses(n: usize, loose: usize) -> String {
        let mut body: String = (1..=n)
            .map(|w| format!(r#"<div type="wit" n="W{w:02}"><ab type="verse" n="V{w}">ojo</ab></div>"#))
            .collect();
        body.extend((1..=loose).map(|i| format!(r#"<ab type="verse" n="L{i}">ojo</ab>"#)));
        body
    }

    #[tokio::test]
    async fn a_listing_shown_in_another_view_pages_its_groups_in_that_view() {
        let sets: &[(&str, &str)] = &[("search.result_sets", VERSES)];
        let body = witnesses(12, 0);
        let p = open_with(&[("A", "<p>nada</p>", sets), ("B", body.as_str(), sets)], DIMENSIONS, None).await;
        let views = slugs(&p.db).await;
        // `verses` has no entry in A: the overview, B's groups paged in B.
        let mut request = SearchRequest::new("ojo");
        request.target = Some(TargetRequest::new(Some(&views[0]), "verses"));
        let page = run(&SearchService::new(), &p, request).await.expect("page");
        assert!(page.notices.is_empty());
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert_eq!(model.results[0].slug, views[1]);
        let ContentModel::Groups(groups) = &model.results[0].listings[0].content else {
            panic!("grouped");
        };
        let next = groups.page.as_ref().unwrap().next_href.as_deref().unwrap();
        assert!(next.contains(&format!("in={}&set=verses&gpage=2", views[1])), "{next}");
    }

    #[tokio::test]
    async fn the_group_of_no_value_shows_all_and_a_group_leads_back_to_its_page_of_groups() {
        let sets: &[(&str, &str)] = &[("search.result_sets", VERSES)];
        let body = witnesses(12, 11);
        let p = open_with(&[("Text", body.as_str(), sets)], DIMENSIONS, None).await;
        let slug = slugs(&p.db).await[0].clone();
        let service = SearchService::new();
        // Page 2 of groups: W11, W12 and the 11 entries in no value.
        let request = SearchRequest::new("ojo").show_all(&slug, "verses").on_groups_page(2);
        let page = run(&service, &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Groups(groups) = &model.results[0].listings[0].content else {
            panic!("grouped");
        };
        let none = groups.items.last().unwrap();
        assert_eq!((none.value.as_ref(), none.entries.total), (None, 11));
        let show_all = none.entries.show_all_href.as_deref().expect("more than ten");
        assert_eq!(show_all, format!("/0001/search?v=1&q=ojo&in={slug}&set=verses&group=&gpage=2"));
        let (request, _) = SearchRequest::parse(query_of(show_all));
        let page = run(&service, &p, request).await.expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        let ContentModel::Groups(groups) = &model.results[0].listings[0].content else {
            panic!("grouped");
        };
        let own = groups.items[0].entries.page.as_ref().expect("on its own");
        assert_eq!(
            own.overview_href,
            format!("/0001/search?v=1&q=ojo&in={slug}&set=verses&gpage=2")
        );
    }

    #[tokio::test]
    async fn a_word_of_seventy_tokens_keeps_its_hit_in_the_landing_link() {
        // One typed word that splits into 70 tokens.
        let words = vec!["x"; 70].join(".");
        let p = open(&[("Text", format!("<p>{words}</p>").as_str(), &[])]).await;
        let page = run(&SearchService::new(), &p, SearchRequest::new(words.clone()))
            .await
            .expect("page");
        let model = page_model(&datei_server::serve::Base::default(), "0001", &p.project, &page);
        assert!(!model.results.is_empty(), "{:?} {:?}", model.state, model.notices);
        let ContentModel::Entries(entries) = &model.results[0].listings[0].content else {
            panic!("plain");
        };
        let link = entries.items[0].link.as_deref().expect("a link");
        let (landing, notices) = Landing::parse(query_of(link)).unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        let hit = landing.hit.expect("the hit survives");
        assert_eq!(hit.last - hit.first, 69);
    }

    #[tokio::test]
    async fn the_way_back_from_a_landing_drops_what_the_results_dropped() {
        let p = bibles().await;
        let (landing, _) = Landing::parse("q=ojo&f.wit=1553&f.nope=x&view=nowhere").unwrap();
        let drawn = landing_model(&datei_server::serve::Base::default(), "0001", &p.project, &landing, None);
        assert_eq!(drawn.back_to_results_href, "/0001/search?v=1&q=ojo&f.wit=1553");
        assert!(!drawn.requested);
    }
}

/// Letters with a view-scoped search offering the book filter, a second
/// view with a scoped search offering none, an excluded view with a label,
/// and a view without one; Genesis only in the letters, Exodus only in the
/// last view, both views with the verse listing.
async fn scoped() -> Published {
    let letters: &[(&str, &str)] = &[
        ("search.result_sets", VERSES),
        ("search.scoped_label", "Search the letters"),
        ("search.scoped_filters", r#"["book"]"#),
    ];
    let notes: &[(&str, &str)] = &[("search.scoped_label", "Search the notes")];
    let excluded: &[(&str, &str)] = &[("search.exclude", "true"), ("search.scoped_label", "Search nothing")];
    let other: &[(&str, &str)] = &[("search.result_sets", VERSES)];
    open_with(
        &[
            (
                "Letters",
                r#"<div type="wit" n="1553"><div type="book" n="GEN"><ab type="verse" n="G1">ojo</ab></div></div>"#,
                letters,
            ),
            ("Notes", "<p>ojo nota</p>", notes),
            ("Excluded", "<p>ojo</p>", excluded),
            (
                "Other",
                r#"<div type="wit" n="1726"><div type="book" n="EXO"><ab type="verse" n="E1">ojo</ab></div></div>"#,
                other,
            ),
        ],
        DIMENSIONS,
        None,
    )
    .await
}

fn scoped_to(q: &str, scope: &str) -> SearchRequest {
    SearchRequest { scope: Some(scope.into()), ..SearchRequest::new(q) }
}

#[tokio::test]
async fn a_view_scoped_search_searches_its_view_and_offers_its_filters_with_the_view_s_values() {
    let p = scoped().await;
    let views = slugs(&p.db).await;
    let page = run(&SearchService::new(), &p, scoped_to("ojo", &views[0])).await.expect("page");
    assert!(page.notices.is_empty());
    assert_eq!(page.request.scope.as_deref(), Some(views[0].as_str()));
    assert_eq!(labels(&page), ["Letters"]);
    let offered: Vec<&str> = p
        .project
        .offered_filters(&page.request)
        .iter()
        .map(|f| f.dimension.id.as_str())
        .collect();
    assert_eq!(offered, ["book"]);
    assert_eq!(options(&p, &page, "book"), [("GEN".into(), true)]);

    // The project search offers every filter with every value.
    let page = run(&SearchService::new(), &p, SearchRequest::new("ojo")).await.expect("page");
    assert_eq!(labels(&page), ["Letters", "Notes", "Other"]);
    assert_eq!(options(&p, &page, "book"), [("GEN".into(), true), ("EXO".into(), true)]);
}

#[tokio::test]
async fn a_scope_drops_the_view_filter_and_what_it_does_not_offer() {
    let p = scoped().await;
    let views = slugs(&p.db).await;
    let mut request = scoped_to("ojo", &views[0])
        .toggle_filter("wit", "1553")
        .toggle_filter("book", "GEN")
        .toggle_filter("book", "EXO");
    request.views.insert(views[3].clone());
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(
        page.notices,
        [
            PageNotice::FilterValueUnknown { filter: "book".into(), value: "EXO".into() },
            PageNotice::FilterUnknown("wit".into()),
        ]
    );
    assert!(page.request.views.is_empty());
    assert_eq!(page.request.filters.keys().collect::<Vec<_>>(), ["book"]);
    assert_eq!(labels(&page), ["Letters"]);
}

#[tokio::test]
async fn a_scope_without_declared_filters_offers_none() {
    let p = scoped().await;
    let views = slugs(&p.db).await;
    let page = run(&SearchService::new(), &p, scoped_to("ojo", &views[1])).await.expect("page");
    assert_eq!(labels(&page), ["Notes"]);
    assert!(p.project.offered_filters(&page.request).is_empty());
    let page = run(
        &SearchService::new(),
        &p,
        scoped_to("ojo", &views[1]).toggle_filter("book", "GEN"),
    )
    .await
    .expect("page");
    assert_eq!(page.notices, [PageNotice::FilterUnknown("book".into())]);
}

#[tokio::test]
async fn a_scope_naming_no_view_scoped_search_is_the_project_search() {
    let p = scoped().await;
    let views = slugs(&p.db).await;
    // An excluded view, a view without a label, a view that does not exist.
    for scope in [views[2].as_str(), views[3].as_str(), "nowhere"] {
        let page = run(&SearchService::new(), &p, scoped_to("ojo", scope)).await.expect("page");
        assert!(page.notices.is_empty());
        assert_eq!(page.request.scope, None);
        assert_eq!(labels(&page), ["Letters", "Notes", "Other"]);
    }
}

#[tokio::test]
async fn an_invalid_scope_with_reading_state_is_the_project_request() {
    let p = scoped().await;
    let mut request = scoped_to("ojo", "nowhere");
    request.carried = [("hide", "wB"), ("datei-mode", "alt")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    let project = run(&SearchService::new(), &p, SearchRequest::new("ojo")).await.expect("page");
    assert_eq!(page.request, project.request);
}

#[tokio::test]
async fn a_listing_without_in_is_the_scope_s() {
    let p = scoped().await;
    let views = slugs(&p.db).await;
    let mut request = scoped_to("ojo", &views[0]);
    request.target = Some(TargetRequest::new(None, "verses"));
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert!(page.notices.is_empty());
    assert_eq!(labels(&page), ["Letters"]);

    // A listing of another view is no listing of the scope.
    let mut request = scoped_to("ojo", &views[0]);
    request.target = Some(TargetRequest::new(Some(&views[3]), "verses"));
    let page = run(&SearchService::new(), &p, request).await.expect("page");
    assert_eq!(page.notices, [PageNotice::ViewNotSearched(views[3].clone())]);
    assert_eq!(page.request.target, None);
}

#[tokio::test]
async fn a_scope_on_the_only_searched_view_searches_it() {
    let only: &[(&str, &str)] = &[("search.scoped_label", "Search")];
    let p = open(&[("Only", "<p>rot</p>", only)]).await;
    let view = slugs(&p.db).await[0].clone();
    let page = run(&SearchService::new(), &p, scoped_to("rot", &view)).await.expect("page");
    assert!(page.notices.is_empty());
    assert_eq!(page.request.scope, Some(view));
    assert_eq!(labels(&page), ["Only"]);
}
