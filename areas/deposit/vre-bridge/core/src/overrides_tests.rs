use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::{Allowlist, AllowlistEntry, Applied, Delta, Difference, Overrides, Refusal, ServerId, ServerSettings};

fn server(id: &str) -> ServerId {
    ServerId::parse(id).unwrap()
}

/// `SC=server,…`.
fn list(text: &str) -> Allowlist {
    let entries = text
        .split(',')
        .filter_map(|entry| entry.split_once('='))
        .map(|(shortcode, id)| AllowlistEntry { shortcode: shortcode.to_owned(), server: server(id) })
        .collect();
    Allowlist::new(entries)
}

/// `prod` and `stage` fully configured, only `prod` with an IIIF base.
fn servers() -> BTreeMap<ServerId, ServerSettings> {
    let configured = |iiif_base: Option<&str>| ServerSettings {
        base_url: "https://api.example.test".to_owned(),
        iiif_base: iiif_base.map(str::to_owned),
        key_id: "kid".to_owned(),
        signing_key_file: PathBuf::from("/run/secrets/key.pem"),
    };
    BTreeMap::from([
        (server("prod"), configured(Some("https://iiif.example.test"))),
        (server("stage"), configured(None)),
    ])
}

fn add(shortcode: &str, server: &str) -> Delta {
    Delta::Add { shortcode: shortcode.to_owned(), server: server.to_owned() }
}

fn remove(shortcode: &str) -> Delta {
    Delta::Remove { shortcode: shortcode.to_owned() }
}

fn move_to(shortcode: &str, server: &str) -> Delta {
    Delta::Server { shortcode: shortcode.to_owned(), server: server.to_owned() }
}

/// `delta` applied to `allowlist`, no project shipping a file mapping.
fn apply(allowlist: &str, delta: &Delta) -> Result<Applied, Refusal> {
    list(allowlist).apply(delta, &servers(), false)
}

#[test]
fn test_apply_add_remove_and_server_change_the_list_sorted() {
    assert_eq!(
        apply("0803=prod", &add("0001", "stage")),
        Ok(Applied::Changed(list("0001=stage,0803=prod")))
    );
    assert_eq!(
        apply("0803=prod,0854=prod", &remove("0803")),
        Ok(Applied::Changed(list("0854=prod")))
    );
    assert_eq!(
        apply("0803=prod", &move_to("0803", "stage")),
        Ok(Applied::Changed(list("0803=stage")))
    );
}

#[test]
fn test_apply_delta_changing_nothing_is_unchanged() {
    assert_eq!(apply("0803=prod", &add("0803", "prod")), Ok(Applied::Unchanged));
    assert_eq!(apply("0803=prod", &move_to("0803", "prod")), Ok(Applied::Unchanged));
    assert_eq!(apply("0803=prod", &remove("0854")), Ok(Applied::Unchanged));
}

#[test]
fn test_apply_bad_shortcode_refused_unquoted() {
    for delta in [add("08a3", "prod"), remove("0803 "), move_to("<b>", "prod")] {
        let refusal = apply("0803=prod", &delta).unwrap_err();
        assert_eq!(refusal, Refusal::Shortcode, "{delta:?}");
        assert!(!refusal.to_string().contains(delta.shortcode()), "{refusal}");
    }
}

#[test]
fn test_apply_unknown_partial_or_malformed_server_refused() {
    // `rdu-31` stands for a server with a URL but no key: not among the fully configured ones.
    for id in ["rdu-31", "Prod", ""] {
        assert_eq!(apply("0803=prod", &add("0854", id)), Err(Refusal::UnknownServer), "{id:?}");
        assert_eq!(apply("0803=prod", &move_to("0803", id)), Err(Refusal::UnknownServer), "{id:?}");
    }
}

#[test]
fn test_apply_add_of_listed_project_with_another_server_refused() {
    assert_eq!(
        apply("0803=prod", &add("0803", "stage")),
        Err(Refusal::Listed { shortcode: "0803".to_owned(), server: server("prod") })
    );
}

#[test]
fn test_apply_server_change_of_unlisted_project_refused() {
    assert_eq!(
        apply("0803=prod", &move_to("0854", "stage")),
        Err(Refusal::NotListed { shortcode: "0854".to_owned() })
    );
}

#[test]
fn test_apply_mapping_project_on_server_without_iiif_base_refused() {
    let refusal = Err(Refusal::NoIiifBase { server: server("stage"), shortcode: "0001".to_owned() });
    assert_eq!(list("0803=prod").apply(&add("0001", "stage"), &servers(), true), refusal);
    assert_eq!(list("0001=prod").apply(&move_to("0001", "stage"), &servers(), true), refusal);
    assert_eq!(
        list("0803=prod").apply(&add("0001", "prod"), &servers(), true),
        Ok(Applied::Changed(list("0001=prod,0803=prod")))
    );
}

#[test]
fn test_apply_delta_emptying_the_list_refused() {
    assert_eq!(apply("0803=prod", &remove("0803")), Err(Refusal::Empty));
}

#[test]
fn test_overrides_applied_to_the_environment_give_the_effective_list() {
    let environment = list("0803=prod,0854=prod,0868=prod");
    let effective = list("0001=stage,0854=stage,0868=prod");

    let overrides = Overrides::between(&environment, &effective);

    assert_eq!(overrides.applied_to(&environment), effective);
    assert!(!overrides.is_empty());
}

#[test]
fn test_overrides_undone_leave_none() {
    let environment = list("0803=prod,0854=prod");
    let undone = [
        (list("0001=stage,0803=prod,0854=prod"), remove("0001")),
        (list("0803=stage,0854=prod"), move_to("0803", "prod")),
    ];
    for (effective, undo) in undone {
        assert!(!Overrides::between(&environment, &effective).is_empty());
        let applied = effective.apply(&undo, &servers(), false);
        let Ok(Applied::Changed(after)) = applied else {
            panic!("{applied:?}")
        };
        assert_eq!(Overrides::between(&environment, &after), Overrides::default(), "{undo:?}");
    }
}

#[test]
fn test_differences_name_each_added_removed_and_moved_project_by_shortcode() {
    let environment = list("0803=prod,083C=prod,0868=stage");
    let effective = list("0803=prod,083C=stage,0854=prod");

    let differences = Overrides::between(&environment, &effective).differences(&environment);

    assert_eq!(
        differences,
        [
            Difference::Moved {
                shortcode: "083C".to_owned(),
                from: server("prod"),
                to: server("stage")
            },
            Difference::Added { shortcode: "0854".to_owned(), server: server("prod") },
            Difference::Removed { shortcode: "0868".to_owned() },
        ]
    );
    assert_eq!(Overrides::default().differences(&environment), []);
}
