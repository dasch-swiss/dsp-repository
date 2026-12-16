//! The level each realisation shows, stamped on the edition's wrapper as
//! `data-datei-level-{realisation}`: from the toggle option a request holds,
//! else the view's setting, else the project's.

#![allow(clippy::disallowed_methods)]

use axum::http::StatusCode;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::TempDir;

use crate::toggles_carry::{get, seed};

const CORRECTIONS: &str = r#"{"name":"corrections","places":[{"element":"choice","forms":["sic","corr"]}]}"#;

const BOUND_TOGGLES: &str = r#"[
    {"name":"mode","label":"Mode","default":"base","options":[
        {"name":"base","label":"base"},
        {"name":"alt","label":"alt","levels":{"corrections":"sic","spelling":"all"}}]}]"#;

const SPELLING: &str = r#"data-datei-level-spelling="norm""#;

/// Declares the realisations and sets `toggles` and `view_setting` on `chapters`.
fn configure(assets: &TempDir, toggles: &str, view_setting: Option<&str>) {
    let mut db = IrDb::open(&assets.path().join("0001.sqlite")).expect("open");
    let realisations = crate::support::realisations(&[CORRECTIONS, crate::support::SPELLING_REALISATION]);
    db.with_lifecycle_tx(|tx| {
        IrDb::set_realisations_in_conn(tx.conn(), &realisations)?;
        let view =
            datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "chapters")?.expect("chapters view");
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewToggles, &toggles.into())?;
        if let Some(setting) = view_setting {
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewRealisation, &setting.into())?;
        }
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .expect("configure");
    db.close().expect("close");
}

#[tokio::test]
async fn test_stamp_toggle_option_bound_to_a_level_changes_with_each_options_url() {
    let assets = seed();
    configure(&assets, BOUND_TOGGLES, None);

    let (status, base) = get(&assets, "/0001/chapters/chunk/1").await;
    assert_eq!(status, StatusCode::OK);
    assert!(base.contains(SPELLING), "project level of spelling");
    assert!(!base.contains("data-datei-level-corrections"));

    let (_, alt) = get(&assets, "/0001/chapters/chunk/1?datei-mode=alt").await;
    assert!(alt.contains(r#"data-datei-level-corrections="sic""#));
    assert!(!alt.contains("data-datei-level-spelling"), "all stamps nothing");

    let (_, explicit) = get(&assets, "/0001/chapters/chunk/1?datei-mode=base").await;
    assert_eq!(explicit, base);
}

#[tokio::test]
async fn test_stamp_view_setting_and_project_level_apply_when_no_toggle_selects() {
    let assets = seed();
    configure(
        &assets,
        r#"[{"name":"mode","label":"Mode","default":"base","options":[
            {"name":"base","label":"base"},{"name":"alt","label":"alt"}]}]"#,
        Some(r#"{"corrections":{"level":"corr"},"spelling":{"level":"all"}}"#),
    );
    let (_, body) = get(&assets, "/0001/chapters/chunk/1").await;
    assert!(body.contains(r#"data-datei-level-corrections="corr""#));
    assert!(!body.contains("data-datei-level-spelling"), "view all beats the project level");
}

#[tokio::test]
async fn test_stamp_popover_slot_renders_inside_the_stamped_element() {
    let assets = seed();
    configure(&assets, BOUND_TOGGLES, None);
    {
        let mut db = IrDb::open(&assets.path().join("0001.sqlite")).expect("open");
        db.with_lifecycle_tx(|tx| {
            let view =
                datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "chapters")?.expect("chapters view");
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewPopoverSlots, &r#"["links"]"#.into())
        })
        .expect("popover");
        db.close().expect("close");
    }
    let (_, body) = get(&assets, "/0001/chapters/chunk/1").await;
    let stamp = body.find(SPELLING).expect("stamp");
    let wrapper = body[..stamp].rfind("<div").expect("wrapper tag");
    let popover = body.find(r#"<div popover id="slot-popover-links""#).expect("popover");
    let grid = body.find(r#"<div class="datei-grid""#).expect("grid");
    assert!(wrapper < grid && grid < popover, "grid and popover follow the stamped wrapper");
}

#[tokio::test]
async fn test_stamp_project_without_realisations_adds_no_level_attribute() {
    let assets = seed();
    let (_, body) = get(&assets, "/0001/chapters/chunk/1").await;
    assert!(!body.contains("data-datei-level"));
}

#[tokio::test]
async fn test_stamp_checkbox_toggle_bound_to_a_level_applies_only_when_checked() {
    let assets = seed();
    configure(
        &assets,
        r#"[{"name":"norm","label":"Normalised","options":[
            {"name":"on","label":"on","levels":{"spelling":"norm"}}]}]"#,
        Some(r#"{"spelling":{"level":"all"}}"#),
    );

    let (status, checked) = get(&assets, "/0001/chapters/chunk/1?datei-norm=on").await;
    assert_eq!(status, StatusCode::OK);
    assert!(checked.contains(SPELLING), "checked option binds spelling to norm");

    let (_, unchecked) = get(&assets, "/0001/chapters/chunk/1?datei-norm=off").await;
    assert!(
        !unchecked.contains("data-datei-level-spelling"),
        "unchecked falls back to the view's all"
    );

    let (_, default) = get(&assets, "/0001/chapters/chunk/1").await;
    assert_eq!(default, unchecked);
}
