//! The bridge's pages over `FakeAuthenticator`: who gets which answer on every route, the status
//! page of an active and an inactive bridge, its projects, and the refusal's log line.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use chrono::NaiveTime;
use tower::ServiceExt;
use vre_bridge_core::{FailureReason, Outcome};
use vre_bridge_ports::{FakeAuthenticator, FakeDirectory, Group, Groups, Principal};
use vre_bridge_store::history::{Event, History, Kind};

use crate::clock::FakeClock;
use crate::history::HistoryState;
use crate::test_support::{display, logs, Dirs, FakeVre, Plays, Recording};
use crate::{BridgeWeb, Inactive, Online, OnlineSizes, RawSettings, RefreshReport, SigningKeyFiles, VreBridge};

/// The account kinds every route is checked for, by session cookie value; `None` is signed out.
pub(crate) const KINDS: [(&str, Option<&[Group]>); 5] = [
    ("staff-only", Some(&[Group::Staff] as &[Group])),
    ("rdu", Some(&[Group::Staff, Group::Rdu])),
    ("depositor-in-staff", Some(&[Group::Depositor, Group::Staff])),
    ("depositor-only", Some(&[Group::Depositor])),
    ("signed-out", None),
];

/// Every route of the bridge, a path it matches, the methods it answers, and whether a staff
/// account's `GET` on an inactive bridge returns to the status page (an override route). A route
/// missing here fails [`test_every_route_answers_each_account_kind`].
const ROUTES: &[(&str, &str, &[&str], bool)] = &[
    ("/vre-bridge", "/vre-bridge", &["GET"], false),
    ("/vre-bridge/history", "/vre-bridge/history", &["GET"], false),
    (
        "/vre-bridge/projects/{shortcode}/refresh",
        "/vre-bridge/projects/0803/refresh",
        &["POST"],
        false,
    ),
    ("/vre-bridge/overrides", "/vre-bridge/overrides", &["GET", "POST"], true),
    ("/vre-bridge/overrides/confirm", "/vre-bridge/overrides/confirm", &["GET"], true),
];

/// The signed-in principal of account kind `kind` (one of [`KINDS`] but `signed-out`).
pub(crate) fn principal(kind: &str) -> Principal {
    let (_, groups) = KINDS.iter().find(|(k, _)| *k == kind).expect("an account kind");
    Principal {
        account_id: format!("account-{kind}"),
        display_name: format!("Name of {kind}"),
        groups: groups.expect("signed in").iter().copied().collect::<Groups>(),
        signed_out_at: SystemTime::now() + Duration::from_secs(3600),
    }
}

pub(crate) fn authenticator() -> FakeAuthenticator {
    let fake = FakeAuthenticator::new();
    for (kind, groups) in KINDS {
        if groups.is_some() {
            fake.insert_session(kind, principal(kind));
        }
    }
    fake
}

pub(crate) fn app(bridge: &VreBridge) -> axum::Router {
    app_with(bridge, FakeDirectory::new())
}

pub(crate) fn app_with(bridge: &VreBridge, directory: FakeDirectory) -> axum::Router {
    bridge.router(BridgeWeb {
        authenticator: Arc::new(authenticator()),
        directory: Arc::new(directory),
        css_href: "/assets/app.css".to_owned(),
        traceparent: || None,
    })
}

pub(crate) fn inactive() -> VreBridge {
    VreBridge::inactive(Inactive::NotConfigured, &opentelemetry::global::meter("test"))
}

/// An active bridge whose clock reads `now`, with the nightly run at `nightly_at` in Zurich.
fn active(dirs: &Dirs, now: &str, nightly_at: &str) -> VreBridge {
    let clock = Arc::new(FakeClock::at(now));
    let mut settings = dirs.settings("0803=prod");
    settings.nightly_at = NaiveTime::parse_from_str(nightly_at, "%H:%M").unwrap();
    settings.time_zone = "Europe/Zurich".to_owned();
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    dirs.bridge(settings, vre, Arc::new(Recording::default()), clock)
}

pub(crate) async fn send(app: &axum::Router, method: &str, uri: &str, kind: &str) -> Response<Body> {
    let mut request = Request::builder().method(method).uri(uri);
    if kind != "signed-out" {
        request = request.header("cookie", format!("session={kind}"));
    }
    app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}

pub(crate) async fn body(response: Response<Body>) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

pub(crate) fn location(response: &Response<Body>) -> Option<&str> {
    response.headers().get("location").and_then(|value| value.to_str().ok())
}

#[tokio::test]
async fn test_every_route_answers_each_account_kind() {
    // Overrides on, so every route is mounted.
    let bridge = inactive().with_overrides();
    for path in VreBridge::every_route_path() {
        assert!(
            ROUTES.iter().any(|(listed, ..)| *listed == path),
            "{path} has no expectation: add it to ROUTES"
        );
    }
    let app = app(&bridge);
    for (route, path, methods, returns_home) in ROUTES {
        assert!(
            bridge.route_paths().any(|declared| declared == *route),
            "{route} is no longer a route"
        );
        for method in ["GET", "POST"] {
            for (kind, _) in KINDS {
                let response = send(&app, method, path, kind).await;
                let status = response.status();
                if !methods.contains(&method) {
                    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{method} {path} as {kind}");
                    continue;
                }
                match kind {
                    "signed-out" => {
                        assert_eq!(status, StatusCode::SEE_OTHER, "{method} {path} as {kind}");
                        let next = if method == "GET" { *path } else { "/vre-bridge" };
                        let expected = format!("/login?next={next}");
                        assert_eq!(location(&response), Some(expected.as_str()), "{method} {path}");
                    }
                    "depositor-only" => {
                        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path} as {kind}");
                        let out = body(response).await;
                        assert!(out.contains(deposit_shell::STAFF_ONLY), "{method} {path}: {out}");
                        assert!(out.contains("DaSCH VRE Bridge"), "{method} {path}: {out}");
                        assert!(!out.contains("DaSCH Metadata Editor"), "{method} {path}: {out}");
                        assert!(!out.contains("<nav"), "{method} {path}: {out}");
                        assert!(out.contains(r#"<a href="/editor/projects" class="text-primary-600"#), "{out}");
                    }
                    // The bridge is inactive: a `POST` starts nothing and returns to its page, and
                    // so does any override route.
                    _ if method == "POST" || *returns_home => {
                        assert_eq!(status, StatusCode::SEE_OTHER, "{method} {path} as {kind}");
                        assert_eq!(location(&response), Some("/vre-bridge"), "{method} {path}");
                    }
                    _ => assert_eq!(status, StatusCode::OK, "{method} {path} as {kind}"),
                }
            }
        }
    }
}

#[test]
fn test_every_nav_href_is_a_route() {
    for (label, href) in vre_bridge_web::NAV {
        assert!(
            inactive().route_paths().any(|path| path == *href),
            "{label} links {href}, no route"
        );
    }
    for (label, href) in vre_bridge_web::NAV_WITH_OVERRIDES {
        assert!(
            inactive().with_overrides().route_paths().any(|path| path == *href),
            "{label} links {href}, no route"
        );
    }
}

#[tokio::test]
async fn test_a_refusal_logs_the_account_id_and_groups() {
    logs();
    let app = app(&inactive());
    let response = send(&app, "GET", "/vre-bridge", "depositor-only").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let text = String::from_utf8(logs().lock().unwrap().clone()).unwrap();
    let line = text
        .lines()
        .find(|line| line.contains("refused a VRE bridge page") && line.contains("account-depositor-only"))
        .unwrap_or_else(|| panic!("no refusal line: {text}"));
    assert!(line.contains("auth.subject=account-depositor-only"), "{line}");
    assert!(line.contains("auth.groups=depositor"), "{line}");
}

#[tokio::test]
async fn test_active_status_page_shows_the_bridges_header_the_state_and_the_next_run() {
    let dirs = Dirs::new();
    let bridge = active(&dirs, "2026-12-15T10:00:00Z", "07:00");
    let app = app(&bridge);
    let out = body(send(&app, "GET", "/vre-bridge", "staff-only").await).await;
    assert!(out.contains("<title>Status — DaSCH VRE Bridge</title>"), "{out}");
    assert_eq!(out.matches("<h1").count(), 1, "{out}");
    assert!(out.contains(">Status</h1>"), "{out}");
    assert!(out.contains(r#"aria-current="page">Status</a>"#), "{out}");
    assert!(out.contains("Name of staff-only"), "{out}");
    assert!(out.contains(r#"action="/logout""#), "{out}");
    assert!(!out.contains("DaSCH Metadata Editor"), "{out}");
    assert!(out.contains("Legal Notice"), "the minimal footer: {out}");
    assert!(out.contains("Active"), "{out}");
    assert!(out.contains("Next run 2026-12-16 06:00 UTC"), "{out}");
}

#[tokio::test]
async fn test_the_editor_link_is_shown_exactly_to_accounts_with_editor_access() {
    let app = app(&inactive());
    for (kind, shown) in [("staff-only", false), ("rdu", true), ("depositor-in-staff", true)] {
        let out = body(send(&app, "GET", "/vre-bridge", kind).await).await;
        assert_eq!(out.contains(r#"<a href="/editor/projects""#), shown, "{kind}: {out}");
        assert_eq!(out.contains(">Metadata Editor</a>"), shown, "{kind}: {out}");
    }
}

/// On 2027-03-28 Zurich's clocks go from 02:00 CET to 03:00 CEST, so a run at 02:30 moves to
/// 03:00 CEST: 01:00 UTC.
#[tokio::test]
async fn test_next_run_on_a_dst_change_day_in_utc_with_the_local_time_in_the_title() {
    let dirs = Dirs::new();
    let bridge = active(&dirs, "2027-03-27T12:00:00Z", "02:30");
    let out = body(send(&app(&bridge), "GET", "/vre-bridge", "rdu").await).await;
    assert!(
        out.contains(r#"<span title="03:00 Europe/Zurich">Next run 2027-03-28 01:00 UTC<span class="sr-only"> (03:00 Europe/Zurich)</span></span>"#),
        "{out}"
    );
}

#[tokio::test]
async fn test_inactive_status_page_answers_200_with_the_reason() {
    let out_of = |bridge: VreBridge| async move {
        let response = send(&app(&bridge), "GET", "/vre-bridge", "staff-only").await;
        assert_eq!(response.status(), StatusCode::OK);
        body(response).await
    };
    for (bridge, reason) in [
        (inactive(), "no output location is configured"),
        (
            VreBridge::inactive(Inactive::NotBuilt, &opentelemetry::global::meter("test")),
            "the VRE bridge could not be built",
        ),
    ] {
        let out = out_of(bridge).await;
        assert!(out.contains("<title>Status — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">The bridge is inactive</h1>"), "{out}");
        assert!(out.contains(reason), "{out}");
        assert!(!out.contains("Next run"), "{out}");
        assert!(!out.contains("<table"), "{out}");
    }
}

#[tokio::test]
async fn test_an_invalid_bridges_page_names_the_variable_and_no_key_id_key_path_or_key() {
    let dirs = Dirs::new();
    let key_path = dirs.lock_dir.path().join("canary-key-path.pem");
    std::fs::write(&key_path, "canary-key-bytes").unwrap();
    let raw = RawSettings {
        key_ids: Some("prod=canary-kid".to_owned()),
        signing_key_files: Some(SigningKeyFiles::from(format!("prod={}", key_path.display()))),
        time_zone: Some("Mars/Olympus_Mons".to_owned()),
        ..dirs.raw("0803=prod")
    };
    let bridge = VreBridge::from_raw(raw, &opentelemetry::global::meter("test"), None);
    assert!(matches!(bridge.inactive_reason(), Some(Inactive::Invalid { .. })));
    let out = body(send(&app(&bridge), "GET", "/vre-bridge", "staff-only").await).await;
    assert!(out.contains("EDITOR_VRE_BRIDGE_TIME_ZONE"), "{out}");
    for canary in ["canary-kid", "canary-key-path", "canary-key-bytes"] {
        assert!(!out.contains(canary), "{canary}: {out}");
    }
}

#[tokio::test]
async fn test_an_invalid_bridges_page_shows_no_path_or_io_error_and_the_log_has_both() {
    let dirs = Dirs::new();
    let missing = dirs.lock_dir.path().join("canary-missing-sync");
    let raw = RawSettings {
        sync_dir: Some(missing.display().to_string()),
        ..dirs.raw("0803=prod")
    };
    let bridge = VreBridge::from_raw(raw, &opentelemetry::global::meter("test"), None);
    let Some(why @ Inactive::Invalid { .. }) = bridge.inactive_reason() else {
        panic!("not invalid: {:?}", bridge.inactive_reason());
    };
    let logged = why.to_string();
    assert!(logged.contains("canary-missing-sync"), "{logged}");
    assert!(logged.contains("No such file"), "{logged}");
    let out = body(send(&app(&bridge), "GET", "/vre-bridge", "staff-only").await).await;
    assert!(
        out.contains("EDITOR_VRE_BRIDGE_SYNC_DIR is not valid; the log names the cause"),
        "{out}"
    );
    for leak in [
        "canary-missing-sync",
        "No such file",
        "os error",
        &display(dirs.lock_dir.path()),
    ] {
        assert!(!out.contains(leak), "{leak}: {out}");
    }
}

// ---------------------------------------------------------------- the projects

const GEN: &str = "20261107T010000Z-0000c0de";

/// An active bridge over `dirs` with `allowlist`, its clock at `now`.
fn active_at(dirs: &Dirs, allowlist: &str, now: &str) -> VreBridge {
    let clock = Arc::new(FakeClock::at(now));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    dirs.bridge(dirs.settings(allowlist), vre, Arc::new(Recording::default()), clock)
}

/// Writes both tokens of `shortcode`, naming [`GEN`].
pub(crate) fn online(dirs: &Dirs, shortcode: &str) {
    dirs.seed(dirs.sync.path(), shortcode, GEN);
    dirs.seed(dirs.media.path(), shortcode, GEN);
}

fn written(rfc3339: &str, sync: u64, media: u64) -> Option<Online> {
    let at: chrono::DateTime<chrono::Utc> = rfc3339.parse().unwrap();
    Some(Online {
        written_at: at.into(),
        sizes: Some(OnlineSizes { sync, media }),
    })
}

fn ended(project: &str, server: &str, outcome: Outcome, at: &str) -> RefreshReport {
    RefreshReport {
        project: project.to_owned(),
        server: Some(vre_bridge_core::ServerId::parse(server).unwrap()),
        outcome,
        duration: Duration::ZERO,
        ended_at: at.parse().unwrap(),
        sizes: None,
        left_out: None,
        trigger: crate::Trigger::Nightly,
        event_key: None,
    }
}

/// The text between `<tr>` and `</tr>` of the row whose header cell holds `shortcode`.
pub(crate) fn row<'a>(out: &'a str, shortcode: &str) -> &'a str {
    let marker = format!(r#"<span class="font-mono">{shortcode}</span>"#);
    let at = out.find(&marker).unwrap_or_else(|| panic!("no row for {shortcode}: {out}"));
    let start = out[..at].rfind("<tr>").unwrap();
    let end = at + out[at..].find("</tr>").unwrap();
    &out[start..end]
}

pub(crate) async fn status_page(bridge: &VreBridge) -> String {
    let response = send(&app(bridge), "GET", "/vre-bridge", "staff-only").await;
    assert_eq!(response.status(), StatusCode::OK);
    body(response).await
}

#[tokio::test]
async fn test_the_table_lists_each_allowlisted_project_in_order_and_no_other_directory() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    online(&dirs, "083C");
    std::fs::create_dir_all(dirs.sync.path().join("0854").join(GEN)).unwrap();
    let bridge = active_at(&dirs, "0803=stage,0868=stage,083C=rdu-31", "2026-12-15T10:05:00Z");
    let report = &bridge.active().report;
    report.refresh(&ended(
        "083C",
        "rdu-31",
        Outcome::Failed(FailureReason::Unreachable),
        "2026-12-15T06:09:00Z",
    ));

    let out = status_page(&bridge).await;

    let heads: Vec<&str> = out
        .split(r#"scope="col">"#)
        .skip(1)
        .map(|rest| &rest[..rest.find("</th>").unwrap()])
        .collect();
    assert_eq!(
        heads,
        [
            "Project",
            "Server",
            "State",
            "Last updated",
            "Size",
            "Left out",
            r#"<span class="sr-only">Actions</span>"#
        ]
    );
    // Allowlist order: sorted by shortcode.
    let order: Vec<usize> = ["0803", "083C", "0868"]
        .iter()
        .map(|sc| out.find(&format!(r#"<span class="font-mono">{sc}</span>"#)).unwrap())
        .collect();
    assert!(order.is_sorted(), "{order:?}: {out}");
    assert!(
        row(&out, "0803").contains("Online") && row(&out, "0803").contains("<td class=\"data-table-cell\">stage</td>")
    );
    assert!(row(&out, "0868").contains("Offline"), "{out}");
    assert!(row(&out, "083C").contains("Online"), "{out}");
    assert!(row(&out, "083C").contains("rdu-31"), "{out}");
    assert!(row(&out, "083C").contains("Last refresh failed: unreachable"), "{out}");
    assert_eq!(out.matches("Last refresh").count(), 1, "{out}");
    // The directory the allowlist does not name has no row: only the pending-removal line.
    assert_eq!(out.matches("0854").count(), 1, "{out}");
    assert!(
        out.contains("0854 is no longer allowlisted; its data is being removed."),
        "{out}"
    );
}

#[tokio::test]
async fn test_last_updated_is_relative_to_the_clock_and_size_sums_both_subtrees() {
    let dirs = Dirs::new();
    for sc in ["0803", "081C", "0868"] {
        online(&dirs, sc);
    }
    let bridge = active_at(
        &dirs,
        "0803=stage,081C=stage,0868=stage,0869=stage,0870=stage",
        "2026-12-15T10:05:00Z",
    );
    let report = &bridge.active().report;
    report.online("0803", written("2026-12-15T06:05:00Z", 2_000_000_000, 405_181_686));
    report.online("081C", written("2026-12-12T06:03:00Z", 200 * 1_048_576, 52 * 1_048_576));
    report.online("0869", None);
    // 0870 was online when last reported, but its tokens are gone now.
    report.online("0870", written("2026-12-15T06:05:00Z", 1, 1));
    // 0868 is online by its tokens, but its sizes were never reported.

    let out = status_page(&bridge).await;

    assert!(
        row(&out, "0803").contains(
            r#"title="2026-12-15 06:05 UTC">4 hours ago<span class="sr-only"> (2026-12-15 06:05 UTC)</span></time>"#
        ),
        "{out}"
    );
    assert!(row(&out, "0803").contains("2.24 GiB"), "{out}");
    assert!(
        row(&out, "081C").contains(r#"title="2026-12-12 06:03 UTC">3 days ago<span"#),
        "{out}"
    );
    assert!(row(&out, "081C").contains("252 MiB"), "{out}");
    assert!(row(&out, "0868").contains(">Never</span>"), "{out}");
    assert!(row(&out, "0868").contains(">Not measured</span>"), "{out}");
    assert!(row(&out, "0869").contains(">Never</span>"), "{out}");
    assert!(row(&out, "0869").contains(">None</span>"), "{out}");
    assert!(row(&out, "0870").contains(">Never</span>"), "{out}");
    assert!(row(&out, "0870").contains(">None</span>"), "{out}");
}

/// Every file and directory below `root`, with each file's bytes.
fn tree(root: &std::path::Path) -> Vec<(std::path::PathBuf, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.push((path.clone(), None));
            found.extend(tree(&path));
        } else {
            found.push((path.clone(), Some(std::fs::read(&path).unwrap())));
        }
    }
    found.sort();
    found
}

#[tokio::test]
async fn test_the_page_renders_while_the_lock_is_held_and_writes_nothing() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    std::fs::create_dir(dirs.sync.path().join("0854")).unwrap();
    let bridge = active_at(&dirs, "0803=stage", "2026-12-15T10:05:00Z");
    let _held = vre_bridge_store::Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();
    let roots = [
        dirs.sync.path(),
        dirs.media.path(),
        dirs.work.path(),
        dirs.lock_dir.path(),
    ];
    let before: Vec<_> = roots.iter().map(|root| tree(root)).collect();

    let out = status_page(&bridge).await;

    assert!(row(&out, "0803").contains("Online"), "{out}");
    let after: Vec<_> = roots.iter().map(|root| tree(root)).collect();
    assert_eq!(before, after);
}

#[tokio::test]
async fn test_an_unreadable_token_shows_its_project_unreadable_and_the_rest_renders() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    online(&dirs, "081C");
    std::fs::write(dirs.sync.path().join("0803").join(".ready"), "not a token").unwrap();
    let bridge = active_at(&dirs, "0803=stage,081C=stage", "2026-12-15T10:05:00Z");

    let out = status_page(&bridge).await;

    assert!(row(&out, "0803").contains("Unreadable"), "{out}");
    assert!(row(&out, "081C").contains("Online"), "{out}");
}

#[tokio::test]
async fn test_the_page_shows_no_generation_t_token_server_last_check_location_size_or_record_date() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    let bridge = active_at(&dirs, "0803=stage", "2026-12-15T10:05:00Z");
    let report = &bridge.active().report;
    report.online("0803", written("2026-12-15T06:05:00Z", 1_000, 2_000));
    report.refresh(&ended("0803", "stage", Outcome::Unchanged, "2026-12-15T09:58:00Z"));
    let lock = vre_bridge_store::Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();
    lock.record_nightly("2026-11-07".parse().unwrap()).unwrap();
    drop(lock);

    let out = status_page(&bridge).await;

    assert!(row(&out, "0803").contains("2.93 KiB"), "the total: {out}");
    // The generation, T (the token's `as_of`), the token's server, the last check, each
    // location's size and the nightly-run record's date.
    for hidden in [
        GEN,
        "c0de",
        "2026-11-19",
        "prod",
        "09:58",
        "1000 B",
        "1.95 KiB",
        "2026-11-07",
    ] {
        assert!(!out.contains(hidden), "{hidden}: {out}");
    }
}

/// The nightly run is held inside 0803's lookup until the test has read the page.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_running_nightly_run_shows_its_line_and_its_project_refreshing_then_idle() {
    use std::sync::mpsc;
    const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

    let dirs = Dirs::new();
    online(&dirs, "081C");
    let (reached, at_lookup) = mpsc::channel::<()>();
    let (go_on, release) = mpsc::channel::<()>();
    let release = std::sync::Mutex::new(release);
    let clock = Arc::new(FakeClock::at("2026-12-15T06:00:00Z"));
    let vre = FakeVre::new(Arc::clone(&clock)).plays(
        "0803",
        Plays::Checks(Box::new(move || {
            reached.send(()).unwrap();
            release
                .lock()
                .unwrap()
                .recv_timeout(WAIT)
                .expect("the test released the lookup");
        })),
    );
    let bridge = Arc::new(dirs.bridge(
        dirs.settings("0803=stage,081C=stage"),
        Arc::new(vre),
        Arc::new(Recording::default()),
        clock,
    ));
    let run = tokio::spawn({
        let bridge = Arc::clone(&bridge);
        async move { bridge.active().nightly_run("2026-12-15".parse().unwrap()).await }
    });
    tokio::task::spawn_blocking(move || at_lookup.recv_timeout(WAIT).expect("the run reached 0803's lookup"))
        .await
        .unwrap();

    let out = status_page(&bridge).await;
    go_on.send(()).unwrap();
    run.await.unwrap();

    assert!(
        out.contains("Nightly run since 06:00 UTC, now at 0803. Refresh is available again when it ends."),
        "{out}"
    );
    assert!(row(&out, "0803").contains("Refreshing"), "{out}");
    assert!(row(&out, "081C").contains("Online"), "{out}");
    let idle = status_page(&bridge).await;
    assert!(!idle.contains("Nightly run since"), "{idle}");
    assert!(!idle.contains("Refreshing"), "{idle}");
}

// ---------------------------------------------------------------- the storage bar

/// The text beside the storage bar, which is hidden from assistive technology.
fn bar_text(out: &str) -> &str {
    const BAR: &str = r#"aria-hidden="true"><span class="block h-full"#;
    assert_eq!(out.matches(BAR).count(), 1, "one bar: {out}");
    let after = &out[out.find(BAR).unwrap()..];
    let start = after.find("</span></span><span>").unwrap() + "</span></span><span>".len();
    &after[start..start + after[start..].find("</span>").unwrap()]
}

#[tokio::test]
async fn test_the_summary_row_has_one_storage_bar_for_sync_and_media_and_stores_the_sample() {
    use crate::space::Location;

    let dirs = Dirs::new();
    let bridge = active_at(&dirs, "0803=stage", "2026-12-15T10:05:00Z");

    let out = status_page(&bridge).await;

    let text = bar_text(&out);
    let total = vre_bridge_store::free_space(dirs.sync.path()).unwrap().total;
    let of_total = format!(" of {} used", vre_bridge_web::status::binary_bytes(total));
    assert!(text.contains(&of_total), "{text}: {out}");
    assert!(!out.contains("Storage unreadable"), "{out}");
    let spaces = &bridge.active().spaces;
    assert!(matches!(spaces.get(Location::Sync), Some(Some(_))));
    assert!(matches!(spaces.get(Location::Media), Some(Some(_))));
    assert_eq!(spaces.get(Location::Work), None, "the page samples sync and media alone");
}

#[tokio::test]
async fn test_an_unreadable_location_shows_storage_unreadable_and_the_rest_renders() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    let bridge = active_at(&dirs, "0803=stage", "2026-12-15T10:05:00Z");
    std::fs::remove_dir_all(dirs.media.path()).unwrap();

    let out = status_page(&bridge).await;

    assert!(out.contains("<span>Storage unreadable</span>"), "{out}");
    assert!(!out.contains(r#"aria-hidden="true"><span class="block h-full"#), "{out}");
    assert!(out.contains("Next run"), "{out}");
    assert!(out.contains(r#"<span class="font-mono">0803</span>"#), "{out}");
}

#[test]
fn test_shown_storage_one_file_system_or_the_smaller_free_fraction() {
    use vre_bridge_store::Space;
    use vre_bridge_web::status::Storage;

    use crate::web::shown_storage;

    let space = |free, total, device| Space { free, total, device };
    // One file system: the same device and size.
    assert_eq!(
        shown_storage(Some(space(60, 100, 1)), Some(space(59, 100, 1))),
        Storage::Used { used: 40, total: 100 }
    );
    // Two: the one with less room left by fraction, not by bytes.
    assert_eq!(
        shown_storage(Some(space(500, 1_000, 1)), Some(space(30, 100, 2))),
        Storage::Used { used: 70, total: 100 }
    );
    assert_eq!(
        shown_storage(Some(space(10, 100, 1)), Some(space(500, 1_000, 2))),
        Storage::Used { used: 90, total: 100 }
    );
    assert_eq!(shown_storage(None, Some(space(30, 100, 2))), Storage::Unreadable);
    assert_eq!(shown_storage(Some(space(30, 100, 2)), None), Storage::Unreadable);
}

#[tokio::test]
async fn test_with_the_history_file_unusable_the_nightly_run_goes_on_and_the_page_says_so() {
    let dirs = Dirs::new();
    // A directory where the file should be: unusable for root too, unlike a read-only directory.
    let db_dir = crate::test_support::temp();
    let file = db_dir.path().join(crate::HISTORY_FILE);
    std::fs::create_dir(&file).unwrap();
    let clock = Arc::new(FakeClock::at("2026-11-20T01:00:00Z"));
    let vre =
        Arc::new(FakeVre::new(Arc::clone(&clock)).plays("0803", Plays::Dump(crate::refresh_tests::public_dump())));
    let recording = Arc::new(Recording::default());
    let bridge = dirs.bridge_with(
        dirs.settings("0803=prod"),
        vre,
        recording.clone(),
        clock,
        HistoryState::open(Some(&file)),
    );

    bridge.active().nightly_run("2026-11-20".parse().unwrap()).await;

    assert_eq!(recording.outcomes(), [("0803".to_owned(), "refreshed")]);
    let out = body(send(&app(&bridge), "GET", "/vre-bridge", "staff-only").await).await;
    assert!(out.contains("History unavailable."), "{out}");
    assert!(!out.contains("No history is kept"), "{out}");
}

#[tokio::test]
async fn test_without_a_history_file_the_page_says_none_is_kept() {
    let dirs = Dirs::new();
    let out = body(
        send(
            &app(&active(&dirs, "2026-12-15T10:00:00Z", "06:00")),
            "GET",
            "/vre-bridge",
            "staff-only",
        )
        .await,
    )
    .await;
    assert!(
        out.contains("No history is kept: <code>EDITOR_DB_DIR</code> is unset."),
        "{out}"
    );
}

// ---------------------------------------------------------------- the history on the page

/// A history in its own directory, kept open by the returned guard.
pub(crate) fn kept_history() -> (tempfile::TempDir, History) {
    let dir = crate::test_support::temp();
    let history = History::open(&dir.path().join(crate::HISTORY_FILE), |body| body()).unwrap();
    (dir, history)
}

/// A finished row of `kind` at `at`, for `project`.
fn row_at(kind: Kind, at: &str, project: Option<&str>, outcome: Option<&str>) -> Event {
    let at: chrono::DateTime<chrono::Utc> = at.parse().unwrap();
    Event {
        ended_at: Some(at),
        trigger: Some(crate::Trigger::Nightly),
        project: project.map(str::to_owned),
        outcome: outcome.map(str::to_owned),
        ..Event::new(kind, at)
    }
}

/// A member's page refresh of `project` at `at`, ended `refreshed`.
fn by_member(at: &str, project: &str, account_id: &str) -> Event {
    Event {
        trigger: Some(crate::Trigger::Page),
        account_id: Some(account_id.to_owned()),
        ..row_at(Kind::Refresh, at, Some(project), Some("refreshed"))
    }
}

/// An active bridge over `dirs` writing to `history`.
fn with_history(dirs: &Dirs, history: &History) -> VreBridge {
    let clock = Arc::new(FakeClock::at("2026-12-15T10:05:00Z"));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    dirs.bridge_with(
        dirs.settings("0803=stage"),
        vre,
        Arc::new(Recording::default()),
        clock,
        HistoryState::Kept(history.clone()),
    )
}

/// The page from the "Recent activity" heading on.
fn recent_section(out: &str) -> &str {
    let start = out
        .find(">Recent activity</h2>")
        .unwrap_or_else(|| panic!("no recent activity: {out}"));
    &out[start..start + out[start..].find("</section>").unwrap()]
}

#[tokio::test]
async fn test_recent_activity_shows_the_latest_five_newest_first_with_a_link_to_all_history() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    for (minute, project) in [
        (1, "0801"),
        (2, "0802"),
        (3, "0803"),
        (4, "0804"),
        (5, "0805"),
        (6, "0806"),
    ] {
        let at = format!("2026-12-15T06:0{minute}:00Z");
        history.append(row_at(Kind::Refresh, &at, Some(project), Some("unchanged")));
    }
    history.append(row_at(Kind::NightlyRun, "2026-12-15T06:07:00Z", None, None));
    assert!(history.flush(Duration::from_secs(10)));

    let out = status_page(&with_history(&dirs, &history)).await;
    let recent = recent_section(&out);

    assert!(
        recent.contains(r#"<a href="/vre-bridge/history" class="link ">All history</a>"#),
        "{recent}"
    );
    let heads: Vec<&str> = recent
        .split(r#"scope="col">"#)
        .skip(1)
        .map(|rest| &rest[..rest.find("</th>").unwrap()])
        .collect();
    assert_eq!(heads, ["When (UTC)", "Project", "What happened", "By"]);
    let whens: Vec<&str> = recent
        .split(r#"<time class="text-neutral-600" datetime=""#)
        .skip(1)
        .map(|rest| &rest[rest.find(">").unwrap() + 1..rest.find("</time>").unwrap()])
        .collect();
    assert_eq!(
        whens,
        [
            "2026-12-15 06:07",
            "2026-12-15 06:06",
            "2026-12-15 06:05",
            "2026-12-15 06:04",
            "2026-12-15 06:03"
        ]
    );
    assert!(recent.contains("Nightly run, 0 min"), "{recent}");
    assert!(!recent.contains("0802"), "{recent}");
}

#[tokio::test]
async fn test_recent_activity_shows_fewer_than_five_as_they_are_and_none_as_nothing_yet() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let bridge = with_history(&dirs, &history);

    let empty = status_page(&bridge).await;
    let recent = recent_section(&empty);
    assert!(recent.contains(">Nothing yet.</p>"), "{recent}");
    assert!(!recent.contains("<table"), "{recent}");

    history.append(row_at(Kind::Refresh, "2026-12-15T06:09:00Z", Some("083C"), Some("failed")));
    history.append(row_at(Kind::Withdrawn, "2026-12-15T06:01:00Z", Some("0854"), None));
    assert!(history.flush(Duration::from_secs(10)));
    let out = status_page(&bridge).await;
    let recent = recent_section(&out);
    assert_eq!(recent.matches("<tr>").count(), 3, "a head row and two: {recent}");
    assert!(
        recent.contains(r#"<span class="text-danger-700">Refresh failed</span>"#),
        "{recent}"
    );
    assert!(recent.contains("Removed from the Access Area"), "{recent}");
}

#[tokio::test]
async fn test_names_come_through_the_directory_and_a_removed_account_reads_so() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    history.append(by_member("2026-12-15T09:58:00Z", "081C", "account-jonas"));
    history.append(by_member("2026-12-15T09:59:00Z", "0803", "account-gone"));
    assert!(history.flush(Duration::from_secs(10)));
    let bridge = with_history(&dirs, &history);

    let directory = FakeDirectory::new().with_account("account-jonas", "Jonas Frei");
    let response = send(&app_with(&bridge, directory), "GET", "/vre-bridge", "staff-only").await;
    let out = body(response).await;
    let recent = recent_section(&out);
    assert!(recent.contains(r#"<td class="data-table-cell">Jonas Frei</td>"#), "{recent}");
    assert!(
        recent.contains(r#"<td class="data-table-cell">A removed account</td>"#),
        "{recent}"
    );
    assert!(!recent.contains("account-"), "no account id: {recent}");

    let response = send(&app_with(&bridge, FakeDirectory::failing()), "GET", "/vre-bridge", "staff-only").await;
    assert_eq!(response.status(), StatusCode::OK);
    let out = body(response).await;
    let recent = recent_section(&out);
    assert_eq!(recent.matches("Name unavailable").count(), 2, "{recent}");
    assert!(
        recent.contains(r#"<span class="font-mono">081C</span>"#),
        "the rows render: {recent}"
    );
}

// ---------------------------------------------------------------- the History page

async fn page_of(app: &axum::Router, uri: &str) -> (StatusCode, String) {
    let response = send(app, "GET", uri, "staff-only").await;
    let status = response.status();
    (status, body(response).await)
}

/// The "When (UTC)" cells of the page's history table, in order.
fn whens(out: &str) -> Vec<String> {
    let table = &out[out.find(r#"<caption class="sr-only">History"#).unwrap()..];
    table
        .split(r#"<time class="text-neutral-600" datetime=""#)
        .skip(1)
        .map(|rest| rest[rest.find(">").unwrap() + 1..rest.find("</time>").unwrap()].to_owned())
        .collect()
}

/// `n` refreshes of `project` a minute apart from 2026-12-14 00:00, the newest last.
fn refreshes(history: &History, project: &str, n: i64) {
    let start: chrono::DateTime<chrono::Utc> = "2026-12-14T00:00:00Z".parse().unwrap();
    for i in 0..n {
        let at = (start + chrono::TimeDelta::minutes(i)).to_rfc3339();
        history.append(row_at(Kind::Refresh, &at, Some(project), Some("unchanged")));
    }
}

#[tokio::test]
async fn test_history_shows_fifty_a_page_newest_first_with_older_entries_exactly_when_more_exist() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    refreshes(&history, "0803", 101);
    assert!(history.flush(Duration::from_secs(10)));
    let app = app(&with_history(&dirs, &history));

    let (status, first) = page_of(&app, "/vre-bridge/history").await;
    assert_eq!(status, StatusCode::OK);
    let heads: Vec<&str> = first
        .split(r#"scope="col">"#)
        .skip(1)
        .map(|rest| &rest[..rest.find("</th>").unwrap()])
        .collect();
    assert_eq!(heads, ["When (UTC)", "Project", "What happened", "By"]);
    let shown = whens(&first);
    assert_eq!(shown.len(), 50, "{first}");
    assert_eq!(
        (shown[0].as_str(), shown[49].as_str()),
        ("2026-12-14 01:40", "2026-12-14 00:51")
    );
    assert!(
        first.contains(r#"<a href="/vre-bridge/history?page=2" class="link ">Older entries</a>"#),
        "{first}"
    );

    let (_, second) = page_of(&app, "/vre-bridge/history?page=2").await;
    assert_eq!(whens(&second).first().map(String::as_str), Some("2026-12-14 00:50"));
    assert!(second.contains("?page=3"), "a 101st entry exists: {second}");

    let (_, last) = page_of(&app, "/vre-bridge/history?page=3").await;
    assert_eq!(whens(&last), ["2026-12-14 00:00"]);
    assert!(!last.contains("Older entries"), "{last}");

    let (status, past) = page_of(&app, "/vre-bridge/history?page=9").await;
    assert_eq!(status, StatusCode::OK);
    assert!(whens(&past).is_empty(), "{past}");
    assert!(past.contains("<tbody></tbody>"), "{past}");
    assert!(!past.contains("Older entries"), "{past}");
}

#[tokio::test]
async fn test_exactly_fifty_entries_have_no_older_entries_link() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    refreshes(&history, "0803", 50);
    assert!(history.flush(Duration::from_secs(10)));
    let (_, out) = page_of(&app(&with_history(&dirs, &history)), "/vre-bridge/history").await;
    assert_eq!(whens(&out).len(), 50);
    assert!(!out.contains("Older entries"), "{out}");
}

#[tokio::test]
async fn test_a_project_filter_shows_only_its_rows_titles_the_page_and_keeps_the_project_when_paging() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    refreshes(&history, "0803", 51);
    history.append(row_at(Kind::Withdrawn, "2026-12-15T06:01:00Z", Some("0854"), None));
    history.append(row_at(Kind::NightlyRun, "2026-12-15T06:00:00Z", None, None));
    assert!(history.flush(Duration::from_secs(10)));
    let app = app(&with_history(&dirs, &history));

    let (_, out) = page_of(&app, "/vre-bridge/history?project=0803").await;
    assert!(out.contains("<title>History: 0803 — DaSCH VRE Bridge</title>"), "{out}");
    assert_eq!(out.matches("<h1").count(), 1, "{out}");
    assert!(out.contains(">History: 0803</h1>"), "{out}");
    assert!(out.contains(r#"<caption class="sr-only">History: 0803</caption>"#), "{out}");
    assert!(out.contains(r#"aria-current="page">History</a>"#), "{out}");
    assert_eq!(whens(&out).len(), 50);
    assert!(
        !out.contains("Removed from the Access Area") && !out.contains("Nightly run,"),
        "{out}"
    );
    assert!(
        out.contains(r#"href="/vre-bridge/history?project=0803&amp;page=2""#),
        "the pager keeps the project: {out}"
    );

    // The filter: "All projects", the allowlist (0803) and the history's other projects, the
    // withdrawn 0854 included; the current filter selected.
    assert!(
        out.contains(concat!(
            r#"<option value="">All projects</option>"#,
            r#"<option value="0803" selected>0803</option>"#,
            r#"<option value="0854">0854</option></select>"#
        )),
        "{out}"
    );

    let (_, withdrawn) = page_of(&app, "/vre-bridge/history?project=0854").await;
    assert_eq!(whens(&withdrawn), ["2026-12-15 06:01"]);
    let (status, none) = page_of(&app, "/vre-bridge/history?project=0ABC").await;
    assert_eq!(status, StatusCode::OK);
    assert!(none.contains("<tbody></tbody>"), "{none}");
    assert!(none.contains(r#"<option value="0ABC" selected>0ABC</option>"#), "{none}");

    let (_, all) = page_of(&app, "/vre-bridge/history?project=").await;
    assert!(all.contains("<title>History — DaSCH VRE Bridge</title>"), "{all}");
    assert!(all.contains(r#"<option value="" selected>All projects</option>"#), "{all}");
    assert!(all.contains("Nightly run, 0 min"), "{all}");
}

#[tokio::test]
async fn test_a_malformed_project_or_page_is_the_bridges_404() {
    let app = app(&inactive());
    for uri in [
        "/vre-bridge/history?project=0803a",
        "/vre-bridge/history?project=..%2F0803",
        "/vre-bridge/history?project=08c3",
        "/vre-bridge/history?page=0",
        "/vre-bridge/history?page=two",
        "/vre-bridge/history?page=99999999999999999999",
    ] {
        let response = send(&app, "GET", uri, "staff-only").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        let out = body(response).await;
        assert!(out.contains("<title>Not found — DaSCH VRE Bridge</title>"), "{uri}: {out}");
        assert!(out.contains("Go to the VRE Bridge"), "{uri}: {out}");
    }
    let response = send(&app, "GET", "/vre-bridge/history?project=0803a", "rdu").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(body(response).await.contains("Go to your projects"));
}

#[tokio::test]
async fn test_an_inactive_bridge_with_a_history_serves_its_entries_and_links_them_from_its_page() {
    let (dir, history) = kept_history();
    // An inactive bridge reads its history as of the system's clock.
    let now = chrono::Utc::now();
    let at = now - chrono::TimeDelta::hours(1);
    history.append(row_at(Kind::Refresh, &at.to_rfc3339(), Some("083C"), Some("failed")));
    let old = (now - chrono::TimeDelta::days(31)).to_rfc3339();
    history.append(row_at(Kind::Withdrawn, &old, Some("0854"), None));
    assert!(history.flush(Duration::from_secs(10)));
    drop(history);
    let bridge = VreBridge::from_raw(
        RawSettings::default(),
        &opentelemetry::global::meter("test"),
        Some(dir.path().join(crate::HISTORY_FILE)),
    );
    assert!(!bridge.is_active());
    let app = app(&bridge);

    let (_, status_out) = page_of(&app, "/vre-bridge").await;
    assert!(status_out.contains(">The bridge is inactive</h1>"), "{status_out}");
    assert!(
        status_out.contains(r#"<a href="/vre-bridge/history" class="link ">View history</a>"#),
        "{status_out}"
    );
    let (status, out) = page_of(&app, "/vre-bridge/history").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(whens(&out), [at.format("%Y-%m-%d %H:%M").to_string()]);
    assert!(out.contains("Refresh failed"), "{out}");
    assert!(out.contains(r#"<option value="083C">083C</option>"#), "{out}");
    assert!(!out.contains("0854"), "a row older than 30 days is left out: {out}");
}

#[tokio::test]
async fn test_the_history_leaves_out_the_entries_older_than_30_days_by_the_bridges_clock() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    // The bridge's clock reads 2026-12-15 10:05; nothing has pruned the older row.
    history.append(row_at(Kind::Withdrawn, "2026-11-15T10:04:59Z", Some("0854"), None));
    history.append(row_at(Kind::Withdrawn, "2026-11-15T10:05:00Z", Some("081C"), None));
    assert!(history.flush(Duration::from_secs(10)));
    let bridge = with_history(&dirs, &history);
    let app = app(&bridge);

    let (_, out) = page_of(&app, "/vre-bridge/history").await;
    assert_eq!(whens(&out), ["2026-11-15 10:05"]);
    assert!(!out.contains("0854"), "neither a row nor a filter choice: {out}");
    let status = status_page(&bridge).await;
    assert!(!recent_section(&status).contains("0854"), "{status}");
}

#[tokio::test]
async fn test_without_a_history_the_history_page_is_its_h1_and_one_line_and_the_nav_keeps_history() {
    let dirs = Dirs::new();
    let db_dir = crate::test_support::temp();
    let file = db_dir.path().join(crate::HISTORY_FILE);
    std::fs::create_dir(&file).unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-15T10:00:00Z"));
    let unusable = dirs.bridge_with(
        dirs.settings("0803=prod"),
        Arc::new(FakeVre::new(Arc::clone(&clock))),
        Arc::new(Recording::default()),
        clock,
        HistoryState::open(Some(&file)),
    );
    let not_kept = active(&dirs, "2026-12-15T10:00:00Z", "06:00");
    for (bridge, line) in [
        (unusable, "History unavailable."),
        (not_kept, "No history is kept: <code>EDITOR_DB_DIR</code> is unset."),
    ] {
        let app = app(&bridge);
        let (status, out) = page_of(&app, "/vre-bridge/history").await;
        assert_eq!(status, StatusCode::OK);
        assert!(out.contains("<title>History — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">History</h1>"), "{out}");
        assert!(out.contains(line), "{out}");
        assert!(!out.contains("<table") && !out.contains(r#"name="project""#), "{out}");
        assert!(out.contains(r#"aria-current="page">History</a>"#), "{out}");
        let (_, status_out) = page_of(&app, "/vre-bridge").await;
        assert!(
            status_out.contains(r#"<a href="/vre-bridge/history""#),
            "the History entry stays: {status_out}"
        );
        assert!(status_out.contains(line), "{status_out}");
    }
}

#[tokio::test]
async fn test_after_a_rebuilt_bridge_the_failure_line_comes_from_the_historys_last_outcome() {
    let dirs = Dirs::new();
    for sc in ["0803", "081C", "0868"] {
        online(&dirs, sc);
    }
    let (_dir, history) = kept_history();
    let ended = |at: &str, project: &str, outcome: &str, reason: Option<&str>| Event {
        reason: reason.map(str::to_owned),
        ..row_at(Kind::Refresh, at, Some(project), Some(outcome))
    };
    history.append(ended("2026-12-14T06:05:00Z", "0803", "refreshed", None));
    history.append(ended("2026-12-15T06:05:00Z", "0803", "failed", Some("unreachable")));
    history.append(ended("2026-12-14T06:06:00Z", "081C", "refused", Some("public-guard")));
    history.append(ended("2026-12-15T06:06:00Z", "081C", "unchanged", None));
    history.append(ended("2026-12-15T06:07:00Z", "0868", "refused", Some("public-guard")));
    // Not allowlisted: nothing to seed.
    history.append(ended("2026-12-15T06:08:00Z", "0854", "failed", Some("busy")));
    assert!(history.flush(Duration::from_secs(10)));
    let clock = Arc::new(FakeClock::at("2026-12-15T10:05:00Z"));
    let bridge = dirs.bridge_with(
        dirs.settings("0803=stage,081C=stage,0868=stage"),
        Arc::new(FakeVre::new(Arc::clone(&clock))),
        Arc::new(Recording::default()),
        clock,
        HistoryState::Kept(history.clone()),
    );

    bridge.active().start_history().await;
    let out = status_page(&bridge).await;

    assert!(row(&out, "0803").contains("Last refresh failed: unreachable"), "{out}");
    assert!(!row(&out, "081C").contains("Last refresh"), "{out}");
    assert!(row(&out, "0868").contains("Last refresh refused: public guard"), "{out}");
    assert_eq!(bridge.active().ledger.get("0854"), None);
}
