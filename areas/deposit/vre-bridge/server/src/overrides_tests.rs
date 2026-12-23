//! The Overrides page, its confirmation and the change it applies: who may reach them and when
//! they exist, what each change does to the next nightly run, every refusal, the drift banner,
//! and what the log and the history get.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use chrono::NaiveDate;
use tower::ServiceExt;
use vre_bridge_core::{Settings, FILE_MAPPING};
use vre_bridge_ports::FakeDirectory;
use vre_bridge_store::history::{Event, History, Kind, Trigger};

use crate::clock::FakeClock;
use crate::history::HistoryState;
use crate::test_support::{lines_of, logs, Dirs, FakeVre, Plays, Recording};
use crate::web_tests::{app, app_with, body, inactive, kept_history, location, online, send, KINDS};
use crate::{RawSettings, VreBridge};

const NOW: &str = "2026-12-15T10:42:00Z";
const OVERRIDES: &str = "/vre-bridge/overrides";
const UNCHANGED: &str = "/vre-bridge/overrides?notice=unchanged";
const FLUSH: Duration = Duration::from_secs(10);

/// `settings` with `stage`, a fully configured server no allowlist entry uses, beside `prod`.
pub(crate) fn with_stage(mut settings: Settings) -> Settings {
    let prod = settings.servers.values().next().unwrap().clone();
    let stage = vre_bridge_core::ServerId::parse("stage").unwrap();
    settings.servers.insert(stage, prod);
    settings
}

/// An active bridge over `dirs` with `allowlist` from `prod`, `stage` configured as well, its
/// overrides on, writing to `history`.
fn bridge(dirs: &Dirs, allowlist: &str, history: HistoryState) -> (Arc<VreBridge>, Arc<FakeVre>) {
    let clock = Arc::new(FakeClock::at(NOW));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    let settings = with_stage(dirs.settings(allowlist));
    let bridge = dirs.bridge_with(settings, vre.clone(), Arc::new(Recording::default()), clock, history);
    (Arc::new(bridge.with_overrides()), vre)
}

fn on(dirs: &Dirs, allowlist: &str) -> Arc<VreBridge> {
    bridge(dirs, allowlist, HistoryState::NotKept).0
}

/// A `POST` of the urlencoded `form` as `kind`.
async fn post(app: &axum::Router, uri: &str, form: &str, kind: &str) -> Response<Body> {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("cookie", format!("session={kind}"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(form.to_owned()))
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn get(bridge: &VreBridge, uri: &str) -> (StatusCode, String) {
    let response = send(&app(bridge), "GET", uri, "staff-only").await;
    (response.status(), body(response).await)
}

/// Posts `form` as `staff-only`; the answer's status and location, or its page.
async fn apply(bridge: &VreBridge, form: &str) -> (StatusCode, Option<String>, String) {
    let response = post(&app(bridge), OVERRIDES, form, "staff-only").await;
    let (status, to) = (response.status(), location(&response).map(str::to_owned));
    (status, to, body(response).await)
}

fn shortcodes(bridge: &VreBridge) -> Vec<String> {
    bridge.active().allowlist().shortcodes()
}

fn looked_up(vre: &FakeVre) -> Vec<String> {
    vre.calls_of("lookup").into_iter().map(|(project, _)| project).collect()
}

fn day(n: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, n).unwrap()
}

/// The text of the `<tr>` whose header cell holds `shortcode`.
fn row<'a>(out: &'a str, shortcode: &str) -> &'a str {
    crate::web_tests::row(out, shortcode)
}

// ---------------------------------------------------------------- with the setting off

#[tokio::test]
async fn test_with_overrides_off_no_override_route_or_entry_exists_for_any_account() {
    let dirs = Dirs::new();
    let active = dirs.bridge(
        dirs.settings("0803=prod"),
        Arc::new(FakeVre::new(Arc::new(FakeClock::at(NOW)))),
        Arc::new(Recording::default()),
        Arc::new(FakeClock::at(NOW)),
    );
    for bridge in [inactive(), active] {
        assert!(!bridge.route_paths().any(|path| path.starts_with(OVERRIDES)));
        let app = app(&bridge);
        for path in [OVERRIDES, "/vre-bridge/overrides/confirm"] {
            for method in ["GET", "POST"] {
                for (kind, _) in KINDS {
                    let response = send(&app, method, path, kind).await;
                    assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path} as {kind}");
                }
            }
        }
        let out = body(send(&app, "GET", "/vre-bridge", "staff-only").await).await;
        assert!(!out.contains("Overrides"), "{out}");
    }
}

// ---------------------------------------------------------------- the page

#[tokio::test]
async fn test_the_page_lists_the_allowlist_with_remove_buttons_and_one_add_or_move_form() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod,0854=prod");

    let (status, out) = get(&bridge, OVERRIDES).await;

    assert_eq!(status, StatusCode::OK);
    assert!(out.contains("<title>Overrides — DaSCH VRE Bridge</title>"), "{out}");
    assert_eq!(out.matches("<h1").count(), 1, "{out}");
    assert!(out.contains(">Overrides</h1>"), "{out}");
    let history = out.find(">History</a>").unwrap();
    assert!(history < out.find(r#"aria-current="page">Overrides</a>"#).unwrap(), "{out}");
    assert!(out.contains(r#"<caption class="sr-only">Allowlist</caption>"#), "{out}");
    for shortcode in ["0803", "0854"] {
        assert!(
            row(&out, shortcode).contains(&format!(r#"aria-label="Remove {shortcode}""#)),
            "{out}"
        );
        assert!(row(&out, shortcode).contains(r#"value="remove""#), "{out}");
    }
    assert!(out.contains(r#"<input type="hidden" name="action" value="add">"#), "{out}");
    // Both fully configured servers, the one no entry uses included; ids only.
    assert!(out.contains(r#"<option value="prod">prod</option>"#), "{out}");
    assert!(out.contains(r#"<option value="stage">stage</option>"#), "{out}");
    assert!(!out.contains("example.test"), "no base URL: {out}");
    assert!(!out.contains("test-kid"), "no key id: {out}");
    assert!(!out.contains("signing-key"), "no key file: {out}");
    assert!(!out.contains("alert-warning"), "no banner while nothing differs: {out}");

    let status_page = get(&bridge, "/vre-bridge").await.1;
    assert!(status_page.contains(r#"<a href="/vre-bridge/overrides""#), "{status_page}");
    assert!(!status_page.contains(r#"aria-current="page">Overrides"#), "{status_page}");
}

#[tokio::test]
async fn test_a_get_of_the_page_or_a_confirmation_changes_nothing() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod,0868=prod");
    for uri in [
        OVERRIDES,
        "/vre-bridge/overrides/confirm?action=add&shortcode=0854&server=prod",
        "/vre-bridge/overrides/confirm?action=remove&shortcode=0803",
    ] {
        assert_eq!(get(&bridge, uri).await.0, StatusCode::OK, "{uri}");
    }
    assert_eq!(shortcodes(&bridge), ["0803", "0868"]);
    assert!(bridge.active().effective().1.is_empty());
}

// ---------------------------------------------------------------- applying a change

#[tokio::test]
async fn test_add_move_and_remove_each_change_what_the_next_nightly_run_reads() {
    let dirs = Dirs::new();
    let (bridge, vre) = bridge(&dirs, "0803=prod,0868=prod", HistoryState::NotKept);
    let active = bridge.active();

    let added = apply(&bridge, "action=add&shortcode=0854&server=stage").await;
    let moved = apply(&bridge, "action=server&shortcode=0868&server=stage").await;
    let removed = apply(&bridge, "action=remove&shortcode=0803").await;

    for answer in [&added, &moved, &removed] {
        assert_eq!((answer.0, answer.1.as_deref()), (StatusCode::SEE_OTHER, Some(OVERRIDES)));
    }
    active.nightly_run(day(16)).await;
    assert_eq!(looked_up(&vre), ["0854", "0868"]);
    let entries = active.allowlist();
    let servers: Vec<(&str, &str)> = entries
        .entries()
        .iter()
        .map(|entry| (entry.shortcode.as_str(), entry.server.as_str()))
        .collect();
    assert_eq!(servers, [("0854", "stage"), ("0868", "stage")]);

    let out = get(&bridge, OVERRIDES).await.1;
    assert!(row(&out, "0854").contains(">added</span>"), "{out}");
    assert!(row(&out, "0868").contains(">was prod</span>"), "{out}");
    assert!(!out.contains(r#"<span class="font-mono">0803</span>"#), "{out}");
}

#[tokio::test]
async fn test_add_or_move_of_a_listed_project_confirms_a_move_or_changes_nothing() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod,0868=prod");

    let (status, out) = get(&bridge, "/vre-bridge/overrides/confirm?action=add&shortcode=0868&server=stage").await;
    assert_eq!(status, StatusCode::OK);
    assert!(out.contains(">Move 0868 to stage?</h1>"), "{out}");
    assert!(out.contains(r#"<input type="hidden" name="action" value="server">"#), "{out}");

    let response = send(
        &app(&bridge),
        "GET",
        "/vre-bridge/overrides/confirm?action=add&shortcode=0868&server=prod",
        "staff-only",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&response), Some(UNCHANGED));
    let out = get(&bridge, UNCHANGED).await.1;
    assert!(out.contains("Nothing changed."), "{out}");
}

#[tokio::test]
async fn test_each_confirmation_names_its_change_whether_the_project_is_online_and_what_a_restart_does() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    let bridge = on(&dirs, "0803=prod,0868=prod");
    for (uri, h1, effect) in [
        (
            "/vre-bridge/overrides/confirm?action=add&shortcode=0854&server=stage",
            "Add 0854 from stage?",
            "fetches 0854 from stage and puts it online. A restart drops this override (on stage at every merge to main, about twice a day), and the nightly run after it takes 0854 offline and later deletes its data.",
        ),
        (
            "/vre-bridge/overrides/confirm?action=add&shortcode=0803&server=stage",
            "Move 0803 to stage?",
            "fetches 0803 from stage and replaces what is online. A restart drops this override (on stage at every merge to main, about twice a day), and 0803 then comes from prod again.",
        ),
        (
            "/vre-bridge/overrides/confirm?action=remove&shortcode=0868",
            "Remove 0868?",
            "takes 0868 offline and later deletes its data; a restart reverts it, and fetches 0868 again if it is offline by then.",
        ),
    ] {
        let (status, out) = get(&bridge, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(out.contains("<title>Confirm override — DaSCH VRE Bridge</title>"), "{out}");
        assert!(out.contains(&format!(">{h1}</h1>")), "{out}");
        assert!(out.contains(effect), "{out}");
        assert!(out.contains(r#"aria-current="page">Overrides</a>"#), "{out}");
    }

    apply(&bridge, "action=server&shortcode=0868&server=stage").await;
    let (_, out) = get(&bridge, "/vre-bridge/overrides/confirm?action=add&shortcode=0868&server=prod").await;
    assert!(out.contains(">Move 0868 to prod?</h1>"), "{out}");
    assert!(
        out.contains("The environment's allowlist lists 0868 from prod too, so a restart keeps it."),
        "{out}"
    );
}

#[tokio::test]
async fn test_a_change_that_changes_nothing_by_then_answers_unchanged() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod");
    let answer = apply(&bridge, "action=add&shortcode=0854&server=prod").await;
    assert_eq!(answer.1.as_deref(), Some(OVERRIDES));
    let again = apply(&bridge, "action=add&shortcode=0854&server=prod").await;
    assert_eq!((again.0, again.1.as_deref()), (StatusCode::SEE_OTHER, Some(UNCHANGED)));
}

// ---------------------------------------------------------------- refusals

/// Answers `uri` as a `GET` and `form` as a `POST`: both must re-render the Overrides page, 409,
/// with the one Danger alert `reason`, the field at fault (or none) and the add form's values.
async fn refused_both_ways(bridge: &VreBridge, query: &str, reason: &str, field: Option<&str>, kept: &[&str]) {
    let get_answer = get(bridge, &format!("/vre-bridge/overrides/confirm?{query}")).await;
    let post_answer = apply(bridge, query).await;
    for (status, out) in [get_answer, (post_answer.0, post_answer.2)] {
        assert_eq!(status, StatusCode::CONFLICT, "{query}: {out}");
        assert!(out.contains("<title>Error: Overrides — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("alert alert-danger").count(), 1, "{query}: {out}");
        assert!(out.contains(reason), "{query}: {out}");
        match field {
            Some(field) => {
                let at = out.find(&format!(r#"id="{field}""#)).unwrap();
                let tag_start = out[..at].rfind('<').unwrap();
                let tag = &out[tag_start..at + out[at..].find('>').unwrap()];
                assert!(tag.contains(r#"aria-invalid="true""#), "{query}: {tag}");
                assert!(tag.contains("autofocus"), "{query}: {tag}");
            }
            None => assert!(!out.contains(r#"aria-invalid="true""#), "{query}: {out}"),
        }
        for value in kept {
            assert!(out.contains(value), "{query} keeps {value}: {out}");
        }
    }
}

#[tokio::test]
async fn test_every_refused_change_re_renders_the_page_409_with_its_reason() {
    let dirs = Dirs::new();
    let mapped = dirs.inputs.path().join("0A10");
    std::fs::create_dir_all(&mapped).unwrap();
    std::fs::write(mapped.join(FILE_MAPPING), "{}").unwrap();
    let bridge = on(&dirs, "0803=prod");

    refused_both_ways(
        &bridge,
        "action=add&shortcode=0854&server=rdu-31",
        "The server is not a fully configured one",
        Some("server"),
        &[r#"value="0854""#],
    )
    .await;
    refused_both_ways(
        &bridge,
        "action=add&shortcode=08x4&server=prod",
        "The project is not a shortcode",
        Some("shortcode"),
        &[r#"value="08x4""#],
    )
    .await;
    refused_both_ways(
        &bridge,
        "action=add&shortcode=0A10&server=prod",
        "Server `prod` has no IIIF base, and project 0A10 ships a file mapping",
        Some("server"),
        &[r#"value="0A10""#],
    )
    .await;
    refused_both_ways(
        &bridge,
        "action=remove&shortcode=0803",
        "The allowlist would be empty",
        None,
        &[],
    )
    .await;
    assert_eq!(shortcodes(&bridge), ["0803"]);
}

#[tokio::test]
async fn test_a_refusal_quotes_no_form_field_but_through_its_checked_text() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod");
    let (status, _, out) = apply(&bridge, "action=add&shortcode=%3Cb%3Ex&server=%3Cscript%3E").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(!out.contains("<script>"), "{out}");
    assert!(!out.contains("<b>x"), "{out}");
}

#[tokio::test]
async fn test_an_unknown_action_is_the_404() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod");
    let (status, _) = get(&bridge, "/vre-bridge/overrides/confirm?action=drop&shortcode=0803").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, ..) = apply(&bridge, "action=drop&shortcode=0803").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_a_post_that_is_not_a_form_answers_the_rejection_and_changes_nothing() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod");
    let request = Request::builder()
        .method("POST")
        .uri(OVERRIDES)
        .header("cookie", "session=staff-only")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"action":"add","shortcode":"0854","server":"prod"}"#))
        .unwrap();
    let response = app(&bridge).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(shortcodes(&bridge), ["0803"]);
}

#[tokio::test]
async fn test_a_confirmation_overtaken_by_another_members_change_is_refused_with_the_current_reason() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod,0854=prod");
    let (status, _) = get(&bridge, "/vre-bridge/overrides/confirm?action=remove&shortcode=0854").await;
    assert_eq!(status, StatusCode::OK);

    let other = post(&app(&bridge), OVERRIDES, "action=remove&shortcode=0803", "rdu").await;
    assert_eq!(other.status(), StatusCode::SEE_OTHER);
    let (status, _, out) = apply(&bridge, "action=remove&shortcode=0854").await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(out.contains("The allowlist would be empty"), "{out}");
    assert_eq!(shortcodes(&bridge), ["0854"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_two_members_changes_sent_together_both_apply() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod");
    let app = app(&bridge);
    let (one, two) = tokio::join!(
        post(&app, OVERRIDES, "action=add&shortcode=0854&server=prod", "staff-only"),
        post(&app, OVERRIDES, "action=add&shortcode=0868&server=stage", "rdu"),
    );
    assert_eq!((one.status(), two.status()), (StatusCode::SEE_OTHER, StatusCode::SEE_OTHER));
    assert_eq!(shortcodes(&bridge), ["0803", "0854", "0868"]);
}

// ---------------------------------------------------------------- an inactive bridge

#[tokio::test]
async fn test_an_inactive_bridge_with_overrides_on_refuses_every_override_and_lists_no_entry() {
    let bridge = VreBridge::from_raw(
        RawSettings { overrides: Some("on".to_owned()), ..RawSettings::default() },
        &opentelemetry::global::meter(crate::METER_SCOPE),
        None,
    );
    assert!(!bridge.is_active());
    let app = app(&bridge);
    for (method, uri) in [
        ("GET", OVERRIDES),
        ("POST", OVERRIDES),
        ("GET", "/vre-bridge/overrides/confirm?action=remove&shortcode=0803"),
    ] {
        let response = send(&app, method, uri, "staff-only").await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{method} {uri}");
        assert_eq!(location(&response), Some("/vre-bridge"), "{method} {uri}");
    }
    let out = body(send(&app, "GET", "/vre-bridge", "staff-only").await).await;
    assert!(!out.contains("Overrides"), "{out}");
}

// ---------------------------------------------------------------- the banner

#[tokio::test]
async fn test_the_banner_shows_on_status_history_and_overrides_but_not_the_confirmation() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (bridge, _) = bridge(&dirs, "0803=prod,083C=prod,0868=prod", HistoryState::Kept(history));
    for form in [
        "action=add&shortcode=0854&server=stage",
        "action=remove&shortcode=0868",
        "action=server&shortcode=083C&server=stage",
    ] {
        assert_eq!(apply(&bridge, form).await.1.as_deref(), Some(OVERRIDES), "{form}");
    }
    let sentence = concat!(
        "This process runs a different allowlist than its environment ",
        "(083C: prod › stage; added 0854 from stage; removed 0868); a restart reverts it and, where needed, refreshes what was moved or removed."
    );
    let target = "0803=prod,083C=stage,0854=stage";
    for uri in ["/vre-bridge", "/vre-bridge/history", OVERRIDES] {
        let (status, out) = get(&bridge, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(out.matches("alert alert-warning").count(), 1, "{uri}: {out}");
        assert!(out.contains(sentence), "{uri}: {out}");
        assert!(out.contains(&format!(">{target}</textarea>")), "{uri}: {out}");
        assert!(out.contains(&format!(r#"data-copy-text="{target}""#)), "{uri}: {out}");
        assert!(
            out.contains(">Target value of EDITOR_VRE_BRIDGE_ALLOWLIST</label>"),
            "{uri}: {out}"
        );
        assert!(out.contains("<code>EDITOR_VRE_BRIDGE_ALLOWLIST</code>"), "{uri}: {out}");
        assert!(out.contains("<code>host_vars/deposit-prod-01.yml</code>"), "{uri}: {out}");
    }
    let confirmation = get(&bridge, "/vre-bridge/overrides/confirm?action=remove&shortcode=0803")
        .await
        .1;
    assert!(confirmation.contains(">Remove 0803?</h1>"), "{confirmation}");
    assert!(!confirmation.contains("alert-warning"), "{confirmation}");
}

#[tokio::test]
async fn test_a_net_zero_sequence_shows_no_banner() {
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod,0868=prod");
    for form in [
        "action=add&shortcode=0854&server=prod",
        "action=server&shortcode=0868&server=stage",
        "action=remove&shortcode=0854",
        "action=server&shortcode=0868&server=prod",
    ] {
        assert_eq!(apply(&bridge, form).await.1.as_deref(), Some(OVERRIDES), "{form}");
    }
    for uri in ["/vre-bridge", OVERRIDES] {
        let out = get(&bridge, uri).await.1;
        assert!(!out.contains("alert-warning"), "{uri}: {out}");
    }
}

// ---------------------------------------------------------------- restart, log and history

#[test]
fn test_a_bridge_built_again_from_the_same_settings_has_no_overrides() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dirs = Dirs::new();
    let raw = RawSettings { overrides: Some("on".to_owned()), ..dirs.raw("0803=prod") };
    let meter = opentelemetry::global::meter(crate::METER_SCOPE);
    let first = VreBridge::from_raw(raw.clone(), &meter, None);
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let applied = runtime.block_on(first.active().apply(
        &vre_bridge_core::Delta::Remove { shortcode: "0803".to_owned() },
        &crate::web_tests::principal("staff-only"),
    ));
    assert!(matches!(applied, Err(vre_bridge_core::Refusal::Empty)));
    let added = runtime.block_on(first.active().apply(
        &vre_bridge_core::Delta::Add { shortcode: "0854".to_owned(), server: "prod".to_owned() },
        &crate::web_tests::principal("staff-only"),
    ));
    assert!(added.is_ok());
    assert!(!first.active().effective().1.is_empty());

    let second = VreBridge::from_raw(raw, &meter, None);

    assert!(second.active().effective().1.is_empty());
    assert_eq!(second.active().allowlist().shortcodes(), ["0803"]);
}

/// The override rows, read as of a year before [`NOW`], so the read leaves out none that is still
/// in the file.
fn override_rows(history: &History) -> Vec<Event> {
    assert!(history.flush(FLUSH));
    let now: chrono::DateTime<chrono::Utc> = NOW.parse().unwrap();
    history
        .recent(now - chrono::TimeDelta::days(365), 100)
        .unwrap()
        .into_iter()
        .filter(|row| row.kind == Kind::Override)
        .collect()
}

#[tokio::test]
async fn test_each_change_logs_the_member_and_writes_an_override_row_shown_in_the_history() {
    logs();
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (bridge, _) = bridge(&dirs, "0803=prod,0868=prod", HistoryState::Kept(history.clone()));
    for form in [
        "action=add&shortcode=0A54&server=stage",
        "action=server&shortcode=0868&server=stage",
        "action=remove&shortcode=0803",
    ] {
        apply(&bridge, form).await;
    }

    let mut rows = override_rows(&history);
    rows.reverse();
    let details: Vec<(Option<&str>, Option<&str>, Option<&str>)> = rows
        .iter()
        .map(|row| (row.project.as_deref(), row.server.as_deref(), row.detail.as_deref()))
        .collect();
    assert_eq!(
        details,
        [
            (Some("0A54"), Some("stage"), Some("add 0A54=stage")),
            (Some("0868"), Some("stage"), Some("server 0868=prod>stage")),
            (Some("0803"), None, Some("remove 0803")),
        ]
    );
    for row in &rows {
        assert_eq!(row.trigger, Some(Trigger::Page));
        assert_eq!(row.account_id.as_deref(), Some("account-staff-only"));
        assert!(row.ended_at.is_some());
    }
    let line = lines_of("0A54")
        .into_iter()
        .find(|line| line.contains("an override changed the effective allowlist"))
        .expect("the override's log line");
    assert!(line.contains("auth.subject=account-staff-only"), "{line}");
    assert!(
        line.contains("vre_bridge.override.action=\"add\"") || line.contains("vre_bridge.override.action=add"),
        "{line}"
    );
    assert!(!line.contains('@'), "no address: {line}");

    let directory = FakeDirectory::new().with_account("account-staff-only", "Mira Huber");
    let response = send(&app_with(&bridge, directory), "GET", "/vre-bridge/history", "staff-only").await;
    let out = body(response).await;
    for phrase in [
        "Override: added from stage",
        "Override: prod › stage",
        "Override: removed from the allowlist",
    ] {
        assert!(out.contains(phrase), "{phrase}: {out}");
    }
    assert!(out.contains("Mira Huber"), "{out}");
}

#[tokio::test]
async fn test_without_a_history_a_change_applies_and_logs_the_same() {
    logs();
    let dirs = Dirs::new();
    let bridge = on(&dirs, "0803=prod");
    let answer = apply(&bridge, "action=add&shortcode=0B54&server=prod").await;
    assert_eq!(answer.1.as_deref(), Some(OVERRIDES));
    assert_eq!(shortcodes(&bridge), ["0803", "0B54"]);
    assert!(lines_of("0B54")
        .iter()
        .any(|line| line.contains("an override changed the effective allowlist")
            && line.contains("auth.subject=account-staff-only")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_page_refresh_in_flight_ends_and_is_reported_when_an_override_removes_its_project() {
    let dirs = Dirs::new();
    let (plays, gate) = Plays::gated();
    let clock = Arc::new(FakeClock::at(NOW));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)).plays("0803", plays));
    let recording = Arc::new(Recording::default());
    let settings = dirs.settings("0803=prod,0868=prod");
    let bridge = dirs.bridge(settings, vre, recording.clone(), clock).with_overrides();

    let started = send(&app(&bridge), "POST", "/vre-bridge/projects/0803/refresh", "staff-only").await;
    assert_eq!(location(&started), Some("/vre-bridge"));
    gate.reached();
    let removed = apply(&bridge, "action=remove&shortcode=0803").await;
    gate.release();
    for _ in 0..1_000 {
        if !recording.outcomes().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    assert_eq!(removed.1.as_deref(), Some(OVERRIDES));
    assert_eq!(recording.outcomes(), [("0803".to_owned(), "failed")]);
    assert_eq!(shortcodes(&bridge), ["0868"]);
}
