//! The bridge's pages over `FakeAuthenticator`: who gets which answer on every route, the status
//! page of an active and an inactive bridge, and the refusal's log line.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use chrono::NaiveTime;
use tower::ServiceExt;
use vre_bridge_ports::{FakeAuthenticator, FakeDirectory, Group, Groups, Principal};

use crate::clock::FakeClock;
use crate::test_support::{display, logs, Dirs, FakeVre, Recording};
use crate::{BridgeWeb, Inactive, RawSettings, SigningKeyFiles, VreBridge};

/// The account kinds every route is checked for, by session cookie value; `None` is signed out.
const KINDS: [(&str, Option<&[Group]>); 5] = [
    ("staff-only", Some(&[Group::Staff] as &[Group])),
    ("rdu", Some(&[Group::Staff, Group::Rdu])),
    ("depositor-in-staff", Some(&[Group::Depositor, Group::Staff])),
    ("depositor-only", Some(&[Group::Depositor])),
    ("signed-out", None),
];

/// Every route of the bridge and the methods it answers. A route missing here fails
/// [`test_every_route_answers_each_account_kind`].
const ROUTES: &[(&str, &[&str])] = &[("/vre-bridge", &["GET"])];

fn authenticator() -> FakeAuthenticator {
    let fake = FakeAuthenticator::new();
    for (kind, groups) in KINDS {
        if let Some(groups) = groups {
            fake.insert_session(
                kind,
                Principal {
                    account_id: format!("account-{kind}"),
                    display_name: format!("Name of {kind}"),
                    groups: groups.iter().copied().collect::<Groups>(),
                    signed_out_at: SystemTime::now() + Duration::from_secs(3600),
                },
            );
        }
    }
    fake
}

fn app(bridge: &VreBridge) -> axum::Router {
    bridge.router(BridgeWeb {
        authenticator: Arc::new(authenticator()),
        directory: Arc::new(FakeDirectory::new()),
        css_href: "/assets/app.css".to_owned(),
        traceparent: || None,
    })
}

fn inactive() -> VreBridge {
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

async fn send(app: &axum::Router, method: &str, uri: &str, kind: &str) -> Response<Body> {
    let mut request = Request::builder().method(method).uri(uri);
    if kind != "signed-out" {
        request = request.header("cookie", format!("session={kind}"));
    }
    app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}

async fn body(response: Response<Body>) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn location(response: &Response<Body>) -> Option<&str> {
    response.headers().get("location").and_then(|value| value.to_str().ok())
}

#[tokio::test]
async fn test_every_route_answers_each_account_kind() {
    for path in VreBridge::route_paths() {
        assert!(
            ROUTES.iter().any(|(listed, _)| *listed == path),
            "{path} has no expectation: add it to ROUTES"
        );
    }
    let app = app(&inactive());
    for (path, methods) in ROUTES {
        assert!(
            VreBridge::route_paths().any(|declared| declared == *path),
            "{path} is no longer a route"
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
                        assert!(out.contains(r#"<a href="/projects" class="text-primary-600"#), "{out}");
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
            VreBridge::route_paths().any(|path| path == *href),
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
        assert_eq!(out.contains(r#"<a href="/projects""#), shown, "{kind}: {out}");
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
        out.contains(r#"<span title="03:00 Europe/Zurich">Next run 2027-03-28 01:00 UTC</span>"#),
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
    let bridge = VreBridge::from_raw(raw, &opentelemetry::global::meter("test"));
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
    let bridge = VreBridge::from_raw(raw, &opentelemetry::global::meter("test"));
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
