use shared_stand_in::{Generation, Provenance, ReadyToken, READABLE_INTERIM_FORMAT_VERSIONS};
use vre_bridge_lift::INTERIM_FORMAT_VERSION;

use crate::{decide, AllowlistEntry, Decision, Demand, EmptyRecord, RefreshReason, Running, ServerId};

const DIGEST: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const OTHER_DIGEST: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";

fn running() -> Running {
    Running::new(DIGEST.to_owned())
}

fn entry() -> AllowlistEntry {
    AllowlistEntry {
        shortcode: "0803".to_owned(),
        server: ServerId::parse("prod").unwrap(),
    }
}

/// A token the running bridge would write for `entry()`, with T `as_of`.
fn token(as_of: &str) -> ReadyToken {
    let running = running();
    ReadyToken {
        provenance: Provenance {
            generation: Generation::parse("20261120T010203Z-9f3a1c2e").unwrap(),
            as_of: as_of.to_owned(),
            server: "prod".to_owned(),
            interim_format_version: running.interim_format_version,
            transformation_version: running.transformation_version,
            inputs_digest: running.inputs_digest,
        },
        previous_generation: None,
    }
}

fn current() -> ReadyToken {
    token("2026-11-20T01:02:03.456Z")
}

/// Each token changed by `change`, in turn in `sync` and in `media`, is forced for `reason`.
fn assert_forced_in_either(change: impl Fn(&mut Provenance), reason: RefreshReason) {
    let mut changed = current();
    change(&mut changed.provenance);
    let unchanged = current();
    for (sync, media) in [(&changed, &unchanged), (&unchanged, &changed)] {
        let decision = decide(Some(sync), Some(media), None, &entry(), &running(), Demand::IfChanged);
        assert_eq!(decision, Decision::Forced(reason), "sync {sync:?}, media {media:?}");
    }
}

#[test]
fn test_decide_no_token_in_one_subtree_forced() {
    let present = current();
    for (sync, media) in [(None, Some(&present)), (Some(&present), None), (None, None)] {
        let decision = decide(sync, media, None, &entry(), &running(), Demand::IfChanged);
        assert_eq!(decision, Decision::Forced(RefreshReason::MissingToken));
    }
}

#[test]
fn test_decide_sync_token_time_unreadable_forced_as_missing() {
    let unreadable = token("yesterday");

    let decision = decide(
        Some(&unreadable),
        Some(&current()),
        None,
        &entry(),
        &running(),
        Demand::IfChanged,
    );

    assert_eq!(decision, Decision::Forced(RefreshReason::MissingToken));
}

#[test]
fn test_decide_server_differs_forced() {
    assert_forced_in_either(|p| p.server = "stage".to_owned(), RefreshReason::OtherServer);
}

#[test]
fn test_decide_interim_format_version_differs_forced() {
    assert_forced_in_either(|p| p.interim_format_version += 1, RefreshReason::InterimFormatVersion);
}

#[test]
fn test_decide_transformation_version_differs_forced() {
    assert_forced_in_either(|p| p.transformation_version += 1, RefreshReason::TransformationVersion);
}

#[test]
fn test_decide_inputs_digest_differs_forced() {
    assert_forced_in_either(|p| p.inputs_digest = OTHER_DIGEST.to_owned(), RefreshReason::InputsDigest);
}

#[test]
fn test_decide_operator_asks_forced() {
    let decision = decide(Some(&current()), Some(&current()), None, &entry(), &running(), Demand::Always);

    assert_eq!(decision, Decision::Forced(RefreshReason::Operator));
}

#[test]
fn test_decide_operator_asks_with_token_missing_reports_missing_token() {
    let decision = decide(None, Some(&current()), None, &entry(), &running(), Demand::Always);

    assert_eq!(decision, Decision::Forced(RefreshReason::MissingToken));
}

#[test]
fn test_decide_current_tokens_check_changes_from_t_minus_60_s() {
    let decision = decide(
        Some(&current()),
        Some(&current()),
        None,
        &entry(),
        &running(),
        Demand::IfChanged,
    );

    let Decision::CheckChanges { cutoff } = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(cutoff, "2026-11-20T01:01:03.456Z".parse().unwrap());
}

#[test]
fn test_decide_t_with_six_fractional_digits_cutoff_keeps_them() {
    let six = token("2026-11-20T00:00:30.123456Z");

    let decision = decide(Some(&six), Some(&current()), None, &entry(), &running(), Demand::IfChanged);

    let Decision::CheckChanges { cutoff } = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(cutoff, "2026-11-19T23:59:30.123456Z".parse().unwrap());
}

#[test]
fn test_decide_t_that_is_not_a_time_reports_missing_token() {
    for as_of in ["", "2026-11-20", "2026-11-20T01:00:00", "2026-02-30T01:00:00Z"] {
        let decision = decide(
            Some(&token(as_of)),
            Some(&current()),
            None,
            &entry(),
            &running(),
            Demand::IfChanged,
        );
        assert_eq!(decision, Decision::Forced(RefreshReason::MissingToken), "{as_of}");
    }
}

#[test]
fn test_the_readers_accept_the_interim_format_version_written() {
    assert!(
        READABLE_INTERIM_FORMAT_VERSIONS.contains(&INTERIM_FORMAT_VERSION),
        "`sync` refuses a token of version {INTERIM_FORMAT_VERSION}: release `access-server` reading it first \
         (docs/src/vre-bridge/operations.md, \"A format bump\")"
    );
}

#[test]
fn test_decide_asked_to_compare_compares_matching_tokens_and_forces_the_others() {
    let present = current();
    let decide_for =
        |sync: &ReadyToken| decide(Some(sync), Some(&present), None, &entry(), &running(), Demand::IfOutputDiffers);
    assert_eq!(decide_for(&present), Decision::CompareOutput);
    assert_eq!(decide_for(&token("not a time")), Decision::Forced(RefreshReason::MissingToken));
    let mut other = current();
    other.provenance.inputs_digest = OTHER_DIGEST.to_owned();
    assert_eq!(decide_for(&other), Decision::Forced(RefreshReason::InputsDigest));
}

fn empty() -> EmptyRecord {
    let running = running();
    EmptyRecord {
        as_of: "2026-11-20T01:02:03.456Z".to_owned(),
        server: "prod".to_owned(),
        interim_format_version: running.interim_format_version,
        transformation_version: running.transformation_version,
        inputs_digest: running.inputs_digest,
        left_out_resources: 3,
        left_out_values: 4,
    }
}

#[test]
fn test_decide_an_empty_project_as_one_whose_tokens_say_the_same() {
    let present = current();
    for demand in [Demand::IfChanged, Demand::IfOutputDiffers, Demand::Always] {
        let decision = decide(None, None, Some(&empty()), &entry(), &running(), demand);
        let with_tokens = decide(Some(&present), Some(&present), None, &entry(), &running(), demand);
        assert_eq!(decision, with_tokens, "{demand:?}");
    }
}

#[test]
fn test_decide_an_empty_project_of_another_bridge_or_server_is_forced() {
    type Case = (fn(&mut EmptyRecord), RefreshReason);
    let cases: [Case; 5] = [
        (|r| r.server = "stage".to_owned(), RefreshReason::OtherServer),
        (|r| r.interim_format_version += 1, RefreshReason::InterimFormatVersion),
        (|r| r.transformation_version += 1, RefreshReason::TransformationVersion),
        (|r| r.inputs_digest = OTHER_DIGEST.to_owned(), RefreshReason::InputsDigest),
        (|r| r.as_of = "yesterday".to_owned(), RefreshReason::MissingToken),
    ];
    for (change, reason) in cases {
        let mut record = empty();
        change(&mut record);
        let decision = decide(None, None, Some(&record), &entry(), &running(), Demand::IfChanged);
        assert_eq!(decision, Decision::Forced(reason), "{record:?}");
    }
}

#[test]
fn test_decide_a_token_wins_over_an_empty_record() {
    let (present, record) = (current(), empty());
    for (sync, media) in [(Some(&present), None), (None, Some(&present))] {
        let decision = decide(sync, media, Some(&record), &entry(), &running(), Demand::IfChanged);
        assert_eq!(decision, Decision::Forced(RefreshReason::MissingToken));
    }
    let mut other = empty();
    other.server = "stage".to_owned();
    let decision = decide(
        Some(&present),
        Some(&present),
        Some(&other),
        &entry(),
        &running(),
        Demand::IfChanged,
    );
    assert!(matches!(decision, Decision::CheckChanges { .. }), "{decision:?}");
}

#[test]
fn test_an_empty_record_is_read_back_and_anything_else_is_none() {
    let record = empty();
    let text = record.to_text().unwrap();
    assert_eq!(EmptyRecord::parse(&text).unwrap(), record);
    for broken in ["", "3 4\n", "{}", text.split_at(text.len() / 2).0] {
        assert!(EmptyRecord::parse(broken).is_err(), "{broken:?}");
    }
}
