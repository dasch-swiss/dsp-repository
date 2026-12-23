//! What a depositor is told about a project, and how the startup comparison
//! decides it.
//!
//! [`ProjectState`] is the closed five-value list a depositor may see.
//! [`Comparison`] is what reading the published set against a local record
//! yields at startup, and the input to the Online decision.
//!
//! The comparison is [`crate::review::diff`], not a second one: a comparison
//! written here would be a second definition of "changed" from the one RDU
//! reviews through, and the two would drift. It leaves out the
//! [`crate::form::registry::GIT_OWNED`] members, as the submit gate does. Nothing canonicalises,
//! sorts or serialises before comparing: `serde_json::Value`'s map equality compares by
//! key, so language-map key order cannot register as a change. Pinned by
//! `tests::language_map_key_order_is_not_a_change`.
use std::collections::BTreeSet;

use shared_metadata::project::ProjectRaw;

use crate::draft::ProjectDraft;
use crate::form::registry::Audience;
use crate::records::{normalize_shortcode, ApprovedRecord, SubmissionState};
use crate::review::diff;

/// The states a depositor may see, and no others; the list is closed.
///
/// A superset of [`SubmissionState`], which is only what the database stores:
/// `Draft` is a `drafts` row and `Online` is derived. [`Self::label`] and
/// [`Self::explanation`] are the normative depositor-facing wording, read by
/// three surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectState {
    /// Being edited: a `drafts` row exists, or the project is not published.
    Draft,
    /// Sent for review, not yet picked up.
    Submitted,
    /// A reviewer has it.
    InReview,
    /// Accepted, waiting for the repository release that carries it.
    Approved,
    /// The published set carries the change. The local record is gone.
    Online,
}

impl ProjectState {
    /// The depositor-facing spelling; the forbidden-word test reads it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Submitted => "Submitted",
            Self::InReview => "In review",
            Self::Approved => "Approved",
            Self::Online => "Online",
        }
    }

    /// Every state, so a legend or an assertion cannot miss one by hand.
    pub const ALL: [Self; 5] = [
        Self::Draft,
        Self::Submitted,
        Self::InReview,
        Self::Approved,
        Self::Online,
    ];

    /// What the state-explanation page says this state means. Here rather than
    /// in a view because the wording is normative.
    #[must_use]
    pub const fn explanation(self) -> &'static str {
        match self {
            Self::Draft => {
                "You are editing this project. Nothing has been sent to DaSCH yet, and you can \
                 change anything. Your work is saved as you go."
            }
            Self::Submitted => {
                "You have sent your changes to DaSCH. They are queued for a reviewer, and you \
                 cannot edit the project while it is waiting."
            }
            Self::InReview => {
                "A DaSCH reviewer is reading your changes. They may accept them, suggest \
                 different wording, or send the project back to you with a note."
            }
            Self::Approved => {
                "DaSCH has accepted your changes. DaSCH publishes approved changes on demand, \
                 usually on the same working day; they then appear on the public site."
            }
            Self::Online => {
                "Your changes are live on the public site. The project now shows what you \
                 submitted, and you can start editing it again whenever you like."
            }
        }
    }

    /// [`Self::explanation`] worded for `audience`: RDU members are told what the
    /// state means for the review queue.
    #[must_use]
    pub const fn explanation_for(self, audience: Audience) -> &'static str {
        match (audience, self) {
            (Audience::Everyone, _) => self.explanation(),
            (Audience::RduOnly, Self::Submitted) => "This project is waiting in the review queue.",
            (Audience::RduOnly, Self::InReview) => "A reviewer has this project open in the review queue.",
            (Audience::RduOnly, Self::Approved) => {
                "Approved and waiting for a release. RDU releases approved changes on demand; until then the \
                 public site shows the previous version."
            }
            (Audience::RduOnly, Self::Draft | Self::Online) => self.explanation(),
        }
    }
}

/// What the startup comparison found for one project.
///
/// Three branches plus a fourth: a project the published set *dropped* while a
/// local record survives. Presence alone cannot tell that from "never
/// published", so [`Self::classify`] separates them by whether the record
/// carries the `id`/`pid` assigned on first publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comparison {
    /// In the published set, with no local record: unchanged.
    Unchanged,
    /// Neither side has this project. Separate from [`Self::Unchanged`]
    /// because that one is the resting state read as Online, and "nothing
    /// anywhere" must never be read that way.
    Absent,
    /// Local only, and never published: no `id` or `pid`. A created project's draft carries the
    /// derived ones, so it compares as [`Self::RemovedUpstream`]; [`classify_record`] tells the
    /// two apart by the created set.
    NewAndUnpublished,
    /// In both, and publishing the local record would change nothing. The
    /// precondition for Online.
    Matches,
    /// In both, and they differ. Carries the member names that differ, so a
    /// collision can name them rather than saying only that something moved.
    Differs { changed: Vec<String> },
    /// A local record exists for a project the published set no longer holds.
    /// Never resolved automatically: the local record is the only surviving
    /// copy of the depositor's work. A created project's record compares here
    /// too; [`classify_record`] reads it as waiting for its first release.
    RemovedUpstream,
}

impl Comparison {
    /// Read the published side against the local side. `local` is whichever
    /// record's draft the caller picked; this only compares. The
    /// [`GIT_OWNED`](crate::form::registry::GIT_OWNED) members are not compared
    /// ([`FieldDiff::counts_as_change`](crate::review::FieldDiff::counts_as_change)): the published
    /// set's copy is the one that counts.
    #[must_use]
    pub fn classify(published: Option<&ProjectRaw>, local: Option<&ProjectDraft>) -> Self {
        match (published, local) {
            (Some(_), None) => Self::Unchanged,
            (None, None) => Self::Absent,
            (None, Some(local)) => {
                if was_published(local) {
                    Self::RemovedUpstream
                } else {
                    Self::NewAndUnpublished
                }
            }
            (Some(published), Some(local)) => {
                let published = ProjectDraft::from_raw(published);
                let changed: Vec<String> = diff(Some(&published), local)
                    .into_iter()
                    .filter(|row| row.counts_as_change(true))
                    .map(|row| row.field)
                    .collect();
                if changed.is_empty() {
                    Self::Matches
                } else {
                    Self::Differs { changed }
                }
            }
        }
    }

    /// Whether this comparison lets an Approved record go Online: [`Self::Matches`]
    /// only. `Unchanged` says there was no record to compare, not that a change
    /// shipped.
    #[must_use]
    pub const fn permits_online(&self) -> bool {
        matches!(self, Self::Matches)
    }

    /// Whether the published set carries this project at all: what separates
    /// "published, nothing pending" (read as Online) from "not published".
    #[must_use]
    pub const fn is_published(&self) -> bool {
        matches!(self, Self::Unchanged | Self::Matches | Self::Differs { .. })
    }
}

/// What one approved record means once its payload is read and compared
/// against the published set. Produced only by [`classify_record`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordClassification {
    /// The published set carries this record's data.
    Published,
    /// Differs: the data is not in the published set yet.
    WaitingForRelease { changed: Vec<String> },
    /// The published set no longer holds this project.
    RemovedUpstream,
    /// The stored payload could not be read as a project draft.
    Unreadable { problem: String },
    /// Readable, but compared as neither published nor local.
    Anomalous,
}

/// Classify one approved record against the published set.
///
/// Parses `record.payload` itself, so every caller, the startup pass and the
/// approved-records page alike, reaches this from the same input rather than a
/// second parse of its own.
///
/// `created` holds the normalized shortcodes of the projects RDU created in the editor. Such a
/// record carries the `id` and `pid` its creation derived, which [`Comparison::classify`] reads
/// as "published once"; absent from the published set, it is waiting for its first release, with
/// every member it holds to publish.
#[must_use]
pub fn classify_record(
    record: &ApprovedRecord,
    published: Option<&ProjectRaw>,
    created: &BTreeSet<String>,
) -> RecordClassification {
    let local = match serde_json::from_str::<ProjectDraft>(&record.payload) {
        Ok(draft) => draft,
        Err(error) => return RecordClassification::Unreadable { problem: error.to_string() },
    };

    match Comparison::classify(published, Some(&local)) {
        Comparison::Matches => RecordClassification::Published,
        Comparison::RemovedUpstream if created.contains(&normalize_shortcode(&record.shortcode)) => {
            RecordClassification::WaitingForRelease {
                changed: diff(None, &local)
                    .into_iter()
                    .filter(|row| row.changed())
                    .map(|row| row.field)
                    .collect(),
            }
        }
        Comparison::RemovedUpstream => RecordClassification::RemovedUpstream,
        Comparison::Differs { changed } => RecordClassification::WaitingForRelease { changed },
        Comparison::NewAndUnpublished | Comparison::Unchanged | Comparison::Absent => RecordClassification::Anomalous,
    }
}

/// Whether this local record describes a project that was published once.
///
/// `id` and `pid` are assigned on first publication and are display-only, so a
/// depositor can neither set nor clear them: a property of the data, not a flag
/// a write path must remember.
fn was_published(local: &ProjectDraft) -> bool {
    ["id", "pid"].iter().any(|field| {
        local
            .get(field)
            .and_then(|value| value.as_str())
            .is_some_and(|text| !text.trim().is_empty())
    })
}

/// The state a depositor is shown for one project.
///
/// Online is the resting state, not a moment: the startup pass discards the
/// local record once its data is published and [`crate::records::ReviewRound`]
/// keeps no payload, so nothing else records that a change shipped. Online is
/// therefore what a published project with nothing pending *is*, and it drops
/// out the moment something is pending again. A live submission outranks a
/// draft: a project cannot be both under review and editable.
#[must_use]
pub fn depositor_state(
    submission: Option<SubmissionState>,
    approved: bool,
    has_draft: bool,
    comparison: &Comparison,
) -> ProjectState {
    if let Some(state) = submission {
        return match state {
            SubmissionState::Submitted => ProjectState::Submitted,
            SubmissionState::InReview => ProjectState::InReview,
            // An `approved` submission row is the window between the reviewer's
            // decision and the record being written; the depositor is told the
            // same thing either way.
            SubmissionState::Approved => ProjectState::Approved,
        };
    }
    if approved {
        // The startup pass discards a matching record, but one approved while
        // this process runs has not met a startup yet; reading it as Approved
        // until the next restart would be a stale label.
        return if comparison.permits_online() {
            ProjectState::Online
        } else {
            ProjectState::Approved
        };
    }
    if has_draft {
        return ProjectState::Draft;
    }
    // Nothing pending. Published means the public site is current (Online);
    // unpublished means there is nothing live to be current, so the project is
    // back at the start.
    if comparison.is_published() {
        ProjectState::Online
    } else {
        ProjectState::Draft
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn draft(value: serde_json::Value) -> ProjectDraft {
        serde_json::from_value(value).expect("an object deserializes as a draft")
    }

    fn published_raw() -> ProjectRaw {
        crate::test_support::sample_raw()
    }

    fn approved_record(payload: &str) -> ApprovedRecord {
        ApprovedRecord {
            id: Uuid::new_v4(),
            shortcode: "0102".to_string(),
            payload: payload.to_string(),
            approved_by: None,
            approved_at: Timestamp::now(),
        }
    }

    /// A payload that differs from the published set by one field.
    fn differing_payload() -> String {
        let raw = published_raw();
        let mut local = ProjectDraft::from_raw(&raw);
        local.set("name", json!("A Name Not Yet Published"));
        serde_json::to_string(&local).expect("a draft serializes")
    }

    #[test]
    fn published_with_no_local_record_is_unchanged() {
        assert_eq!(Comparison::classify(Some(&published_raw()), None), Comparison::Unchanged);
    }

    #[test]
    fn an_identical_local_record_matches_and_permits_online() {
        let raw = published_raw();
        let local = ProjectDraft::from_raw(&raw);
        let comparison = Comparison::classify(Some(&raw), Some(&local));
        assert_eq!(comparison, Comparison::Matches);
        assert!(comparison.permits_online());
    }

    #[test]
    fn a_changed_member_is_named_rather_than_only_counted() {
        // A collision has to say which field moved; "something changed" sends
        // RDU to diff two files by hand.
        let raw = published_raw();
        let mut local = ProjectDraft::from_raw(&raw);
        local.set("name", json!("A Different Name"));
        let comparison = Comparison::classify(Some(&raw), Some(&local));
        let Comparison::Differs { changed } = &comparison else {
            panic!("expected Differs, got {comparison:?}");
        };
        assert_eq!(changed, &["name"]);
        assert!(!comparison.permits_online());
    }

    #[test]
    fn a_git_owned_member_is_not_a_change() {
        // RDU adds a created project's licence and completes its citation in the repository; the
        // approved record still holds the seed.
        let raw = published_raw();
        assert!(
            !raw.legal_info.is_empty(),
            "the fixture must carry a licence for this test to mean anything"
        );
        let mut local = ProjectDraft::from_raw(&raw);
        local.set("legalInfo", json!([]));
        local.set("howToCite", json!("A seeded citation."));
        assert_eq!(Comparison::classify(Some(&raw), Some(&local)), Comparison::Matches);

        local.set("name", json!("A Different Name"));
        assert_eq!(
            Comparison::classify(Some(&raw), Some(&local)),
            Comparison::Differs { changed: vec!["name".to_string()] }
        );
    }

    #[test]
    fn language_map_key_order_is_not_a_change() {
        // Holds because `Value`'s object equality is an `IndexMap` key lookup
        // rather than a positional walk, so nothing sorts or canonicalises first.
        let mut raw = published_raw();
        raw.description = serde_json::from_value(json!({ "de": "Deutscher Text", "en": "English text" }))
            .expect("a multilingual map deserializes");

        // The published side goes through `Multilingual`, a `BTreeMap`, so it
        // is alphabetical: de, then en. The local side is set directly, in the
        // opposite order.
        let mut local = ProjectDraft::from_raw(&raw);
        local.set("description", json!({ "en": "English text", "de": "Deutscher Text" }));

        // Canary: the two sides must really be in different key order, or the
        // assertion below holds for a reason that has nothing to do with the
        // property being pinned. Serialising is how order becomes observable at
        // all — `PartialEq` is exactly what ignores it.
        let published_side = ProjectDraft::from_raw(&raw);
        assert_ne!(
            serde_json::to_string(published_side.get("description").expect("published description"))
                .expect("serializes"),
            serde_json::to_string(local.get("description").expect("local description")).expect("serializes"),
            "the fixture must hold the same tags in different order for this test to mean anything"
        );

        assert_eq!(
            Comparison::classify(Some(&raw), Some(&local)),
            Comparison::Matches,
            "key order must not register as a change"
        );
    }

    #[test]
    fn a_local_record_for_a_project_dropped_upstream_is_its_own_branch() {
        // Not "new and unpublished": the record carries the id and pid DaSCH
        // assigned, so this project was published and has been removed.
        let local = ProjectDraft::from_raw(&published_raw());
        assert_eq!(Comparison::classify(None, Some(&local)), Comparison::RemovedUpstream);
    }

    #[test]
    fn a_local_record_that_was_never_published_is_new_rather_than_removed() {
        let local = draft(json!({ "id": "", "pid": "", "name": "Brand New" }));
        assert_eq!(Comparison::classify(None, Some(&local)), Comparison::NewAndUnpublished);
    }

    #[test]
    fn a_record_with_no_id_members_at_all_is_new_rather_than_removed() {
        let local = draft(json!({ "name": "Brand New" }));
        assert_eq!(Comparison::classify(None, Some(&local)), Comparison::NewAndUnpublished);
    }

    #[test]
    fn approved_goes_online_only_once_the_published_data_matches() {
        assert_eq!(
            depositor_state(None, true, false, &Comparison::Matches),
            ProjectState::Online,
            "REQ-2.4: an approved record matching published data is Online"
        );
        assert_eq!(
            depositor_state(None, true, false, &Comparison::Differs { changed: vec!["name".into()] }),
            ProjectState::Approved,
            "REQ-2.5: still waiting for the release that carries it"
        );
    }

    #[test]
    fn a_live_submission_outranks_a_draft_row() {
        // A project cannot be both under review and editable; the submission is
        // what the depositor is waiting on.
        assert_eq!(
            depositor_state(Some(SubmissionState::InReview), false, true, &Comparison::Unchanged),
            ProjectState::InReview
        );
        assert_eq!(
            depositor_state(Some(SubmissionState::Submitted), false, true, &Comparison::Unchanged),
            ProjectState::Submitted
        );
    }

    #[test]
    fn a_published_project_with_nothing_pending_is_online() {
        // The resting state. If this were Draft, Online would be unobservable:
        // the startup pass discards the record before any depositor loads a page.
        assert_eq!(
            depositor_state(None, false, false, &Comparison::Unchanged),
            ProjectState::Online
        );
    }

    #[test]
    fn a_draft_row_takes_a_published_project_back_out_of_online() {
        assert_eq!(depositor_state(None, false, true, &Comparison::Unchanged), ProjectState::Draft);
    }

    #[test]
    fn an_unpublished_project_with_nothing_pending_is_not_online() {
        // Nothing is live, so there is nothing for Online to be a claim about.
        assert_eq!(depositor_state(None, false, false, &Comparison::Absent), ProjectState::Draft);
        assert_eq!(
            depositor_state(None, false, false, &Comparison::NewAndUnpublished),
            ProjectState::Draft
        );
    }

    #[test]
    fn a_discarded_record_leaves_the_project_reading_online() {
        // The startup pass deletes the record, so the next page load has no
        // submission, no record and no draft, and must say the change is live.
        assert_eq!(
            depositor_state(None, false, false, &Comparison::Unchanged),
            ProjectState::Online
        );
    }

    #[test]
    fn the_five_states_are_exactly_the_requirement() {
        // The list is closed; a sixth state fails here.
        let labels: Vec<&str> = ProjectState::ALL.iter().map(|state| state.label()).collect();
        assert_eq!(labels, ["Draft", "Submitted", "In review", "Approved", "Online"]);
    }

    #[test]
    fn every_state_explains_itself_and_approved_states_the_wait() {
        // Approved is the only state with an expected wait to state.
        for state in ProjectState::ALL {
            assert!(!state.explanation().is_empty(), "{state:?} needs an explanation");
        }
        assert!(
            ProjectState::Approved.explanation().contains("same working day"),
            "REQ-2.6: the Approved explanation states the expected wait"
        );
    }

    #[test]
    fn rdu_is_told_the_queue_wording_where_it_differs_and_never_to_ask_rdu() {
        for state in [ProjectState::Submitted, ProjectState::InReview, ProjectState::Approved] {
            let rdu = state.explanation_for(Audience::RduOnly);
            assert_ne!(rdu, state.explanation(), "{state:?}");
            assert!(!rdu.contains("Ask RDU"), "{state:?}: {rdu}");
            assert_eq!(state.explanation_for(Audience::Everyone), state.explanation(), "{state:?}");
        }
    }

    #[test]
    fn a_differing_record_is_waiting_for_release() {
        let record = approved_record(&differing_payload());
        assert_eq!(
            classify_record(&record, Some(&published_raw()), &BTreeSet::new()),
            RecordClassification::WaitingForRelease { changed: vec!["name".to_string()] }
        );
    }

    #[test]
    fn an_unparseable_payload_is_unreadable_rather_than_a_panic() {
        let record = approved_record("{ not json");
        let classification = classify_record(&record, Some(&published_raw()), &BTreeSet::new());
        assert!(matches!(classification, RecordClassification::Unreadable { .. }));
    }

    #[test]
    fn a_created_projects_record_is_waiting_for_its_first_release_not_removed_upstream() {
        let seeded = serde_json::to_string(&crate::creation::seed("08AB", "Basler Fotoarchiv")).unwrap();
        let mut record = approved_record(&seeded);
        record.shortcode = "08ab".to_string();

        assert_eq!(
            classify_record(&record, None, &BTreeSet::new()),
            RecordClassification::RemovedUpstream,
            "a seeded id and pid read as published once without the registration"
        );
        let RecordClassification::WaitingForRelease { changed } =
            classify_record(&record, None, &BTreeSet::from(["08ab".to_string()]))
        else {
            panic!("a created project's record waits for its release");
        };
        for member in ["shortcode", "id", "pid", "name", "howToCite"] {
            assert!(changed.iter().any(|field| field == member), "{member} in {changed:?}");
        }
    }

    #[test]
    fn a_released_created_project_whose_licence_rdu_added_is_published() {
        // The record holds the seeded citation and empty licence; the released file holds RDU's.
        let released = published_raw();
        let mut local = ProjectDraft::from_raw(&released);
        local.set("legalInfo", json!([]));
        local.set(
            "howToCite",
            json!("Basler Fotoarchiv [database] (DaSCH), https://ark.dasch.swiss/ark:/72163/1/0102."),
        );
        let record = approved_record(&serde_json::to_string(&local).unwrap());

        assert_eq!(
            classify_record(&record, Some(&released), &BTreeSet::new()),
            RecordClassification::Published
        );
    }
}
