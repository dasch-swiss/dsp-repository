//! Two running servers of the same bundle answer the same over the
//! bundle's route set, and a server of a changed bundle is reported
//! per route.

#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

use datei_server::serve::reproduction::{compare_urls, dump_preview, time_routes, url_routes, CompareError};
use tempfile::TempDir;

/// The fixture rebuilt and published under the Shortcode `0001`.
fn bundle() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    datei_server_testing::fixture_model(dir.path(), "0001");
    dir
}

/// Serves the bundle `data` on a free local port, on a thread with its
/// own runtime; returns the server's origin.
fn serve(data: PathBuf) -> String {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async {
            let state = crate::support::state(&data, Default::default(), Default::default())
                .await
                .expect("state");
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            tx.send(listener.local_addr().expect("addr")).expect("send");
            axum::serve(listener, crate::support::mount(Arc::new(state)))
                .await
                .expect("serve");
        });
    });
    format!("http://{}", rx.recv().expect("the server's address"))
}

fn routes_of(data: &Path) -> std::collections::BTreeSet<String> {
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(url_routes(data, "0001", &["Hello".to_string()]))
        .expect("routes")
}

#[test]
fn servers_of_the_same_bundle_answer_the_same_and_units_have_a_panel_none_variant() {
    let data = bundle();
    let routes = routes_of(data.path());
    for route in [
        "/0001/main/chunk/2",
        "/0001/main/chunk/2?panel=none",
        "/0001/main/chunk/0?find.sort=title&panel=none",
    ] {
        assert!(routes.contains(route), "{route} missing from {routes:?}");
    }
    let (a, b) = (serve(data.path().to_path_buf()), serve(data.path().to_path_buf()));
    let report = compare_urls(&routes, &a, &b).expect("compare");
    assert!(report.is_empty(), "{report}");
    let resp = ureq::get(format!("{a}/0001/main/chunk/0"))
        .call()
        .expect("a unit route is answered");
    assert_eq!(resp.status().as_u16(), 200);
    let body = resp.into_body().read_to_string().expect("body");
    assert!(!body.is_empty());
}

#[test]
fn a_server_of_a_changed_bundle_is_reported_per_route() {
    let (old, new) = (bundle(), bundle());
    rusqlite::Connection::open(new.path().join("0001.sqlite"))
        .expect("open")
        .execute_batch("UPDATE views SET label = 'Renamed' WHERE name = 'driven';")
        .expect("edit");
    let routes = routes_of(old.path());
    let (a, b) = (serve(old.path().to_path_buf()), serve(new.path().to_path_buf()));
    let report = compare_urls(&routes, &a, &b).expect("compare");
    let changed = report
        .changed
        .iter()
        .find(|c| c.route == "/0001/driven/chunk/0")
        .expect("the unit changed");
    assert!(changed.hunk.contains("Renamed"), "{}", changed.hunk);
}

#[test]
fn every_unit_route_is_timed_with_its_size() {
    let data = bundle();
    let routes = routes_of(data.path());
    let origin = serve(data.path().to_path_buf());
    let timings = time_routes(&routes, &origin).expect("timings");
    let timed = timings
        .iter()
        .find(|t| t.route == "/0001/main/chunk/2?panel=none")
        .expect("the panel-less unit is timed");
    assert!(timed.size_bytes > 0 && timed.median_ms > 0.0);
    assert_eq!(timings.len(), routes.iter().filter(|r| r.contains("/chunk/")).count());
}

#[test]
fn the_preview_dump_holds_the_preview_fragment_of_every_unit() {
    use datei_web::viewer::carried_query::CarriedQuery;
    use datei_web::viewer::{render_preview_fragment, HighlightSpec, RequestParams};

    let data = bundle();
    let out = TempDir::new().expect("tempdir");
    let written = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(dump_preview(data.path(), "0001", out.path()))
        .expect("dump");

    let units: Vec<String> = routes_of(data.path())
        .into_iter()
        .filter(|r| r.contains("/chunk/") && !r.contains('?'))
        .collect();
    assert!(!units.is_empty());
    assert_eq!(written, units.len());
    for route in &units {
        let (view, n) = route.trim_start_matches("/0001/").split_once("/chunk/").expect("a unit route");
        assert!(out.path().join(view).join(format!("{n}.html")).is_file());
    }

    let conn = rusqlite::Connection::open(data.path().join("0001.sqlite")).expect("open");
    let (view, _, _) = datei_store_build::ir::db::list_views_with_slug_and_label_in_conn(&conn)
        .expect("views")
        .into_iter()
        .find(|(_, slug, _)| slug == "main")
        .expect("the main view");
    let query = std::collections::HashMap::new();
    let params = CarriedQuery::for_view(&datei_web::ReadHandle::new(&conn), view, &query)
        .expect("carried")
        .overlay(&RequestParams::from_query_map(&query));
    let expected = render_preview_fragment(
        &datei_web::ReadHandle::new(&conn),
        view,
        0,
        &datei_store_build::ir::view_spec::materialize(&conn, view)
            .expect("spec")
            .value_variants,
        &HighlightSpec::from_query_map(&query),
        &params,
        "0001",
    )
    .expect("render");
    let dumped = std::fs::read_to_string(out.path().join("main").join("0.html")).expect("file");
    assert!(!expected.is_empty());
    assert_eq!(dumped, expected, "main unit 0");
}

#[test]
fn a_dump_refuses_an_out_dir_that_holds_files() {
    let data = bundle();
    let out = TempDir::new().expect("tempdir");
    std::fs::write(out.path().join("stale.html"), "old").expect("write");
    let err = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(dump_preview(data.path(), "0001", out.path()))
        .expect_err("refused");
    assert!(matches!(err, CompareError::OutNotEmpty(p) if p == out.path()));
}
