//! The project form: `GET` and `POST /editor/projects/{shortcode}/sections/{section}`.
//!
//! `/editor/projects/{shortcode}` redirects here ([`crate::handlers::projects::detail`]).
//!
//! Three invariants, each of which fails silently if changed:
//!
//! - **A write answers Datastar's request only, with 200 even when it refuses.** Every write
//!   handler takes [`Enhanced`], so a plain form post is answered before it runs. Datastar
//!   processes a response body only on a 200, so a `409` would drop the refusal it is carrying. The
//!   outcome goes on the span instead.
//! - **The draft key is `normalize_shortcode`**, not the path segment: `drafts.shortcode` is
//!   exact-match while the published lookup and `may_reach` both fold, so keying as typed gives
//!   `/editor/projects/080c` and `/editor/projects/080C` a row each for one project.
//! - **`Section::fields_for` is the only gate**, deciding both what renders and what is applied, so
//!   a depositor cannot write an RDU-only field by naming it. A field with no declared shape is
//!   never applied, so its stored value rides through untouched.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use deposit_shell::apps::EDITOR;
use editor_core::draft::ProjectDraft;
use editor_core::form::format::FindingKind;
use editor_core::form::registry::{self, Audience, Section};
use editor_core::form::submit::{lines_still_without_language, lines_without_language, over_cap, LineWithoutLanguage};
use editor_core::form::{apply, format, FormBody, Shape};
use editor_core::proposals::{EntityProposal, ProposalFault, ProposalKind, ProposalOperation, ProposalStatus};
use editor_core::records::{
    normalize_shortcode, CreatedProject, DraftRecord, ReviewOutcome, ReviewRound, Submission, SubmissionState,
};
use editor_core::repository::{
    ApprovedRecordRepository, CreatedProjectRepository, DraftRepository, EntityProposalRepository, RepositoryError,
    ReviewRoundRepository, SubmissionRepository, Transition,
};
use editor_core::review::{carried_over, previous_round, RoundReview};
use editor_core::status::{classify_record, RecordClassification};
use editor_core::submission::SubmitRefusal;
use editor_core::vocabulary;
use shared_metadata::is_valid_shortcode;
use uuid::Uuid;

use crate::entity::origin::{entity_url, Origin};
use crate::form::widgets::apply_picker_intents;
use crate::form::INTENT;
use crate::handlers::auth::{Account, Authenticated};
use crate::handlers::{
    agent_search_response, navigate, picker_root, storage_error, Enhanced, SearchParams, StorageSurface,
};
use crate::pages::section as page;
use crate::shell::EditorState;

const SAVE_REFUSED_LOCKED: &str = "This project is in review, so the draft cannot be changed. Nothing was saved.";
const SAVE_REFUSED_STORAGE: &str = "The draft could not be saved. Nothing was changed — try again, and if it keeps \
                                    happening the service needs attention.";
const SUBMIT_REFUSED_INCOMPLETE: &str = "This project cannot be submitted yet: some fields the repository requires \
                                         have no value. Your draft has been saved — fill the remaining fields and \
                                         submit again.";
/// The refusal an unanswered required field renders as.
///
/// Distinct from [`SUBMIT_REFUSED_INCOMPLETE`], which answers a draft that is
/// not a `ProjectRaw` at all and can therefore name no field: this one always
/// carries per-field errors, so it promises them.
const SUBMIT_REFUSED_UNANSWERED: &str = "This project cannot be submitted yet: some required fields have no value. \
                                         Your draft has been saved, and each one is named below with a link to it.";
// Deliberately says nothing about *where* the fields are. Validation is
// whole-project while the form is sectioned, so the fields at fault are
// routinely on another page — a message promising "the fields below" is read
// out beside an empty form on exactly those refusals.
const SUBMIT_REFUSED_INVALID: &str = "This project cannot be submitted yet. Your draft has been saved, and each \
                                      field that needs changing is named below with a link to it.";
const SUBMIT_REFUSED_UNCHANGED: &str = "There is nothing to submit: this project's values are identical to what is \
                                        published. Change something first — a submission with no changes would sit \
                                        in RDU's queue with nothing to review.";
const SUBMIT_REFUSED_RACED: &str = "This project already has a submission waiting for review — somebody submitted \
                                    it while this form was open. Your draft has been saved.";
const SUBMIT_REFUSED_STORAGE: &str = "The submission could not be recorded, so this project is not in RDU's queue. \
                                      Your draft has been saved — try again, and if it keeps happening the service \
                                      needs attention.";
const WITHDRAW_REFUSED_GONE: &str = "There is no submission to take back — RDU finished reviewing it, or it was \
                                     already withdrawn, while this page was open.";
const WITHDRAW_REFUSED_STORAGE: &str = "The submission could not be taken back, so it is still in RDU's queue. Try \
                                        again, and if it keeps happening the service needs attention.";

/// The refusal a body over the per-field cap renders as.
///
/// A write refusal rather than a submit one: applied to a save too, because an
/// over-cap save would otherwise truncate, store, and leave the submit that
/// follows looking at a draft already within the cap.
const WRITE_REFUSED_OVER_CAP: &str = "One field carried more values than this form accepts, so nothing was saved. \
                                      Each one is named below.";

/// The field-level error a field over the cap renders as.
fn over_cap_message(label: &str) -> String {
    format!(
        "\"{label}\" carried more than {} values. Nothing was saved for this field — remove some and save again.",
        editor_core::form::MAX_VALUES_PER_FIELD
    )
}

const DISCARD_REFUSED_GONE: &str = "There is no draft to discard — this form is already showing the project's \
                                    published metadata.";
const DISCARD_REFUSED_SEED: &str = "There is nothing to discard: this form is already showing the project with \
                                    only its shortcode and identifiers.";
const DISCARD_REFUSED_LOCKED: &str = "This project is in review, so its draft cannot be discarded. Take the \
                                      submission back first if you want to start over.";
const DISCARD_REFUSED_STORAGE: &str = "The draft could not be discarded, so it is still there. Try again, and if \
                                       it keeps happening the service needs attention.";

/// The refusal an unresolvable agent reference renders as.
const SUBMIT_REFUSED_UNKNOWN_AGENT: &str = "This project cannot be submitted yet: it refers to a person or \
                                            organisation the repository does not have. Your draft has been saved, \
                                            and each one is named below with a link to it.";

/// What a proposal problem renders as beside the proposal it names.
pub(crate) fn proposal_fault_message(kind: ProposalKind, fault: ProposalFault) -> String {
    match fault {
        ProposalFault::Unreadable => "its stored data could not be read".to_string(),
        ProposalFault::Finding(finding) => {
            let label = crate::entity::finding_label(kind, finding.field).unwrap_or(finding.field);
            match finding.index {
                Some(index) => format!("{label}, entry {}: {}", index + 1, finding.message),
                None => format!("{label}: {}", finding.message),
            }
        }
    }
}

/// The field-level error an unresolvable agent reference renders as.
fn unknown_agent_message(id: &str) -> String {
    format!(
        "\"{id}\" is not a person or organisation the repository knows. Pick one from the suggestions, or ask RDU \
         to add it."
    )
}

const SUBMIT_REFUSED_UNLISTED_LANGUAGE: &str = "This project cannot be submitted yet: a data language is not one the \
                                                repository recognises. Your draft has been saved, and each one is \
                                                named below with a link to it.";

fn unlisted_language_message(value: &str) -> String {
    format!("\"{value}\" is not in the language list.")
}

/// The refusal a typed placeholder sentinel renders as.
const SUBMIT_REFUSED_SENTINEL: &str = "This project cannot be submitted yet: a field holds a word the repository \
                                       reserves for \"no value yet\". Your draft has been saved, and each one is \
                                       named below with a link to it.";

const SUBMIT_REFUSED_LANGUAGE: &str = "This project cannot be submitted yet: a line has text but no language. Your \
                                       draft has been saved without that line, which is marked below.";

/// The refusal a value without its format, or over its field's character limit, renders as.
const SUBMIT_REFUSED_FORMAT: &str = "This project cannot be submitted yet: some values are not in the format they \
                                     need or are longer than their limit. Your draft has been saved, and each \
                                     field that needs changing is named beside it, or below with a link when it \
                                     is in another section.";

/// The field-level error a field holding a format finding renders as. The control
/// itself says which value and why, where the field has one.
const FORMAT_FIELD_MESSAGE: &str = "A value in this field is not in the format it needs.";

/// The refusal an unfinished entity proposal of this project's own renders as.
const SUBMIT_REFUSED_PROPOSAL_INCOMPLETE: &str = "This project cannot be submitted yet: a person or organisation \
                                                   you started has not been finished. Your draft has been saved, \
                                                   and each one is named below with a link to it.";

/// The refusal `PROPOSE_CHANGES` renders as when the posted entity is missing or names nobody.
const PROPOSE_REFUSED_UNKNOWN_ENTITY: &str = "No person or organisation was picked, or the one picked is not one \
                                              the repository knows, so nothing was started.";

/// The refusal a `Conflict` from [`EntityProposalRepository::create_new`] renders as: two proposals
/// of the same kind computed the same next id at once, which is rare but not impossible.
const PROPOSE_REFUSED_RACED: &str = "Something else claimed the same id at the same moment. Nothing was started \
                                     — try again.";

/// The refusal a `Conflict` from [`EntityProposalRepository::create_change`] renders as: a
/// concurrent request started a live proposal for that entity after this one read the project's
/// proposals.
const PROPOSE_REFUSED_ALREADY_LIVE: &str = "This project already has a change proposed for that person or \
                                            organisation. Nothing new was started — open the existing proposal \
                                            instead.";

/// The refusal a storage failure renders as for any of the three propose intents.
const PROPOSE_REFUSED_STORAGE: &str = "The proposal could not be recorded. Nothing was started — try again, and \
                                       if it keeps happening the service needs attention.";

/// The field-level error a typed placeholder sentinel renders as.
///
/// Names the words, because the control shows the field as *empty* once one is
/// stored: told only that the value is wrong, a depositor looks at a blank box.
/// Says what to do with it too — the way out is a real value or a genuine
/// clear, and for an optional field those are different acts.
const SENTINEL_MESSAGE: &str = "\"MISSING\" and \"CALCULATED\" are reserved here for a value that is not filled in \
                                yet, so this field reads as empty to the rest of the platform. Enter the real value, \
                                or clear the field if there is nothing to record.";

/// The field-level error an unanswered required field renders as.
///
/// Names neither the field nor its section, because both renderings supply
/// them: in the reader's own section the message sits directly under the
/// field's label, and elsewhere `errors_elsewhere` prefixes it with the label
/// and a link to the section that holds it.
const UNANSWERED_MESSAGE: &str = "Required before this project can be submitted, and it has no value yet.";

/// The field-level error an unresolvable `temporalCoverage` entry renders as.
///
/// Says what to do, not only what is wrong: the `Reference` variant always
/// resolves, so refusing is only defensible while the message names that way out.
fn unresolved_message(name: &str) -> String {
    format!(
        "\"{name}\" cannot be matched to a date range, and the repository needs one for every period. Either pick \
         the period from ChronOntology instead of typing it, or ask RDU to add it to the date table."
    )
}

/// Which fields and sections this reader sees.
pub(crate) fn audience_of(user: &Account) -> Audience {
    if user.actor.groups.has(editor_ports::Group::Rdu) {
        Audience::RduOnly
    } else {
        Audience::Everyone
    }
}

/// Everything both handlers need, once the request is known to be allowed.
struct Context<'a> {
    section: &'static Section,
    audience: Audience,
    /// The draft as it stands: the stored one, or the published project
    /// pre-filled, or empty for a project with neither.
    draft: ProjectDraft,
    /// The stored row, `None` when nothing has been saved over the published
    /// metadata yet. Its `created_at` is preserved across a save.
    record: Option<DraftRecord>,
    /// Set while a submission is awaiting or under review.
    locked: Option<page::Locked>,
    /// Whether an approved change is waiting for the release that carries it.
    /// Not a lock: approve is the only outcome that does not hand
    /// the project back, so the form stays editable.
    awaiting_release: bool,
    /// The pending submission, when there is one. The same read `locked` comes
    /// from, kept rather than reduced to a flag: withdrawing needs its id, and
    /// a second lookup could see a different row.
    submission: Option<Submission>,
    /// The newest finished round, member by member; [`Self::returned`] is the part that locks and
    /// labels fields.
    review: Option<RoundReview>,
    /// When this reader's session ends, whichever of the two deadlines comes
    /// first.
    ///
    /// On the context because every rendering wants it and it costs nothing:
    /// the guard already read the session row it comes from.
    signed_out_at: DateTime<Utc>,
    /// Who last saved the draft, when that was somebody other than this reader.
    ///
    /// Resolved here rather than in the view, and only when it is somebody
    /// else: a draft this reader saved themselves is the ordinary case, so the
    /// name would be noise, and skipping it avoids a user lookup on every
    /// ordinary form render.
    last_editor: Option<String>,
    /// The agents an id field may refer to.
    ///
    /// On the context rather than reached through `state` in the view, because
    /// `view` is given the resolved request and not the whole application —
    /// which is what keeps a renderer from quietly acquiring a second source of
    /// truth about the project.
    agents: editor_core::agents::AgentScope<'a>,
    /// This project's own entity proposals, every status.
    ///
    /// Read once here rather than filtered at each use: [`Self::agents`] is built from it (only the
    /// referenceable ones contribute), `editor_core::submission::check` walks the live ones, and
    /// the summary panel renders the live ones too — three readers of one list rather than
    /// three queries that could disagree about which proposals exist.
    proposals: Vec<EntityProposal>,
    /// The body that was posted, or `None` on a `GET`.
    ///
    /// Part of the resolved request rather than an argument threaded through
    /// the thirteen refusal call sites, and only repeatable fields read it.
    /// What they need is the one thing the draft cannot hold: a row a depositor
    /// added but has not filled in. Such a row is never stored — an empty row
    /// must not reach a published file — so it lives in the form, and the body
    /// is where a re-render finds it again.
    posted: Option<&'a FormBody>,
    /// The latest finished review round, or `None` for a project nobody has
    /// reviewed.
    ///
    /// From `review_rounds` rather than from the draft, because the note has to
    /// be read beside the outcome it belongs to and only the round carries
    /// both. A save therefore cannot disturb it, which is what the column on
    /// `drafts` needed a rule to guarantee.
    ///
    /// Which outcomes render is decided in `page::section::persistent_box`.
    round: Option<RoundStrings>,
    /// Every finished round of the project, newest first, of which [`Self::round`] is the head.
    /// Submit reads the round a resubmission answers from it (`review::previous_round`).
    rounds: Vec<ReviewRound>,
    /// The published project's name, for the heading and the tab title.
    project_name: Option<&'a str>,
    /// What the published project holds, for the value a length finding exempts.
    published: Option<ProjectDraft>,
    /// The registration, for a project RDU created and the published set does not carry yet.
    created: Option<CreatedProject>,
    /// The state the project list shows for this project, for the rail's state card.
    project_state: editor_core::status::ProjectState,
}

/// One round's owned strings and values, so the view can borrow them.
struct RoundStrings {
    outcome: ReviewOutcome,
    note: Option<String>,
    at: String,
    substitutions: Vec<page::Substitution>,
    recorded: bool,
}

impl Context<'_> {
    /// The name the heading and the tab title show: the published one, or a created project's as
    /// [`editor_core::creation::shown`] gives it, the rule the project list uses.
    fn name(&self) -> Option<&str> {
        self.project_name.or_else(|| {
            self.created
                .as_ref()
                .map(|created| editor_core::creation::shown(Some(&self.draft), "name", &created.name))
        })
    }

    /// The round being answered: the newest, when it asked for changes. After an approval, a
    /// rejection or a withdrawal nothing is locked or labelled. Carry-over reads the newest round
    /// that is not a withdrawal instead (`review::previous_round`).
    fn returned(&self) -> Option<&RoundReview> {
        self.review.as_ref().filter(|review| review.returns_draft())
    }

    /// Whether `field` is one RDU accepted in the round being answered, fixed until the project
    /// is submitted again.
    ///
    /// The applier skip reads this, not just the renderer: a control that does not render still
    /// posts nothing, but a hand-built body can name the field anyway, and an accepted value must
    /// not re-enter review altered.
    fn accepts(&self, field: &str) -> bool {
        self.returned().is_some_and(|review| review.accepts(field))
    }

    /// What "Discard draft" leaves of a created project, and `None` for any other. Built from
    /// the stored spelling of the shortcode, which is display-only.
    fn created_seed(&self, shortcode: &str) -> Option<ProjectDraft> {
        let created = self.created.as_ref()?;
        let spelling = self
            .draft
            .get("shortcode")
            .and_then(|value| value.as_str())
            .unwrap_or(shortcode);
        Some(editor_core::creation::reseed(spelling, &created.name))
    }

    /// Whether the draft holds nothing beyond what a created project is reseeded with, so there
    /// is nothing for a discard to remove.
    fn is_created_seed(&self, shortcode: &str) -> bool {
        self.created_seed(shortcode).is_some_and(|seed| seed == self.draft)
    }

    /// The submission a withdrawal would take back, if there is one.
    ///
    /// `Approved` is excluded: that record is on its way to a pull request and
    /// is no longer the depositor's to take back — deleting it is exactly the
    /// terminal-state failure a reject landing after an approve would cause.
    /// The renderer and the handler both read this, so the control cannot be
    /// offered where the write would refuse.
    fn pending_submission(&self) -> Option<&Submission> {
        self.submission.as_ref().filter(|s| s.state.is_pending())
    }
}

/// Resolve a request, or the response that refuses it.
///
/// The order is deliberate and matches [`crate::handlers::projects::detail`]: shape, then
/// authorization, then anything that reads state. A 404 for an unpublished
/// shortcode and a 403 for a published one would make the pair an oracle for
/// which projects exist, to a reader who is not allowed to know.
#[expect(
    clippy::result_large_err,
    reason = "the Err is the response the handler returns as-is, once per request"
)]
async fn context<'a>(
    state: &'a EditorState,
    user: &Account,
    shortcode: &str,
    section_id: &str,
    signed_out_at: DateTime<Utc>,
) -> Result<Context<'a>, Response> {
    if !is_valid_shortcode(shortcode) {
        return Err(crate::shell::not_found(state, user));
    }
    if !user.actor.may_reach(shortcode) {
        tracing::info!(
            auth.subject = %user.id,
            project.shortcode = %shortcode,
            "refused a project that is not assigned to this account"
        );
        return Err(crate::shell::forbidden(state, user, crate::handlers::projects::NOT_ASSIGNED));
    }

    let audience = audience_of(user);
    // A section this reader does not see is a 404 rather than a 403: unlike the
    // project above, the reader invented the segment, and there is no assigned project
    // question a 403 would be answering. `legal` is RDU-only, and a depositor's
    // rail does not link to it at all.
    let Some(section) = registry::section(section_id)
        .filter(|section| registry::sections_for(audience).any(|visible| visible.id == section.id))
    else {
        return Err(crate::shell::not_found(state, user));
    };

    let key = normalize_shortcode(shortcode);
    let record = match DraftRepository::find(&*state.editor, &key).await {
        Ok(record) => record,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read this project's draft", &error)),
    };
    // Only when somebody else saved it: two members of one project team is the
    // normal case, and this is what turns a silent overwrite into a named one.
    // A draft this reader saved themselves needs no name, which also keeps this
    // lookup off every ordinary render. An account since removed leaves its id
    // on the row; the lookup finds nobody, and it reads as unknown.
    let last_editor = match record.as_ref().map(|record| record.updated_by) {
        Some(Some(editor)) if editor != user.id => match state.directory.display_names(&[editor.to_string()]).await {
            Ok(found) => found
                .into_iter()
                .find(|(id, _)| *id == editor.to_string())
                .map(|(_, name)| name),
            // Not worth refusing the whole page over: the name is a courtesy
            // beside the timestamp, and the timestamp is what says the draft
            // moved.
            Err(error) => {
                tracing::warn!(error = %error, "could not read the draft's last editor");
                None
            }
        },
        _ => None,
    };

    // Each pending state (`SubmissionState::is_pending`) locks with its own `page::Locked` reason,
    // so this keeps its own exhaustive match. Approved does not lock: editing again starts the
    // next cycle rather than disturbing a review in progress.
    let submission = match SubmissionRepository::find_by_shortcode(&*state.editor, &key).await {
        Ok(submission) => submission,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read this project's submission", &error)),
    };
    let locked = submission.as_ref().and_then(|submission| match submission.state {
        SubmissionState::Submitted => Some(page::Locked::Submitted),
        SubmissionState::InReview => Some(page::Locked::InReview),
        SubmissionState::Approved => None,
    });
    let created = match CreatedProjectRepository::find(&*state.editor, &key).await {
        Ok(created) => created,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read this project's registration", &error)),
    };

    // Only a record classified WaitingForRelease carries the "same working day"
    // promise: one the published set dropped or whose payload cannot be read never
    // releases, and one it already carries is Online. Not derived from `locked`:
    // an approval leaves no submission row.
    let awaiting_release = match ApprovedRecordRepository::find_by_shortcode(&*state.editor, &key).await {
        Ok(approved) => approved.last().is_some_and(|record| {
            matches!(
                classify_record(
                    record,
                    state.published.get(&key),
                    &created.iter().map(|_| key.clone()).collect()
                ),
                RecordClassification::WaitingForRelease { .. }
            )
        }),
        Err(error) => {
            return Err(storage_error(
                state,
                user,
                SURFACE,
                "read this project's approved records",
                &error,
            ))
        }
    };

    // Newest first, so the head is the round that decides what the form says.
    // Read even while a submission is pending: the note describes the round the
    // depositor is answering, and the form is read-only rather than blank.
    let rounds = match ReviewRoundRepository::list_for_shortcode(&*state.editor, &key).await {
        Ok(rounds) => rounds,
        Err(error) => {
            return Err(storage_error(
                state,
                user,
                SURFACE,
                "read this project's review history",
                &error,
            ))
        }
    };
    let latest_round = rounds.first();
    // One parse of the round, read for which fields are fixed, how each is labelled and which
    // values RDU put in place of the depositor's. A second parse could disagree with the first.
    let review = latest_round.map(|round| {
        let (review, error) = RoundReview::of(round);
        if let Some(error) = error {
            // The part that does not parse reads as absent, never as a refusal: a 500 would strand
            // the project until somebody edited the database.
            tracing::error!(
                error = %error,
                project.shortcode = %shortcode,
                "a stored review round could not be parsed; its unreadable part is ignored"
            );
        }
        review
    });

    let round = latest_round.map(|round| RoundStrings {
        outcome: round.outcome,
        note: round.note.clone(),
        at: crate::shell::format_instant(round.at),
        substitutions: review
            .iter()
            .flat_map(RoundReview::substitutions)
            .filter_map(|(field, review)| {
                Some(page::Substitution {
                    field: field.to_string(),
                    value: review.substitute?.clone(),
                    submitted: review.recorded.and_then(|recorded| recorded.submitted).cloned(),
                })
            })
            .collect(),
        recorded: review.as_ref().is_some_and(RoundReview::is_recorded),
    });

    // Every status, not only the live ones: `AgentScope::with_proposals` also resolves an
    // `Accepted` proposal, which the referential-integrity gate needs, and
    // `editor_core::submission::check` needs `is_live` per row to decide which to check (it builds
    // its own scope from the same list).
    let proposals = match EntityProposalRepository::list_for_shortcode(&*state.editor, &key).await {
        Ok(proposals) => proposals,
        Err(error) => {
            return Err(storage_error(
                state,
                user,
                SURFACE,
                "read this project's entity proposals",
                &error,
            ))
        }
    };

    let published = state.published.get(shortcode);
    let draft = match &record {
        // A stored draft supersedes the published metadata: the form pre-fills from what is
        // published, and what was saved wins over it.
        Some(record) => serde_json::from_str(&record.payload).unwrap_or_else(|error| {
            // A payload this build cannot parse is a stored-state problem, and
            // falling back to the published project would silently discard the
            // depositor's work the moment they saved. Empty is the honest
            // answer: the form renders blank, nothing is pre-filled from
            // somewhere else, and a save writes only what is entered.
            tracing::error!(
                error = %error,
                project.shortcode = %shortcode,
                "a stored draft payload could not be parsed"
            );
            ProjectDraft::default()
        }),
        None => published.map(ProjectDraft::from_raw).unwrap_or_default(),
    };

    let project_state = match crate::handlers::projects::project_state(state, shortcode).await {
        Ok(project_state) => project_state,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read this project's state", &error)),
    };

    Ok(Context {
        section,
        audience,
        draft,
        record,
        locked,
        awaiting_release,
        submission,
        review,
        round,
        rounds,
        last_editor,
        signed_out_at,
        agents: editor_core::agents::AgentScope::with_proposals(&state.agents, &proposals),
        proposals,
        posted: None,
        project_name: published.map(|project| project.name.as_str()),
        published: published.map(ProjectDraft::from_raw),
        created,
        project_state,
    })
}

/// Whether this `GET` follows a discard on an entity form, which navigates here naming the
/// proposal it withdrew; see [`discarded_proposal`]. An `Option`, so a missing value answers no
/// notice rather than a 400.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct ShowParams {
    discarded_proposal: Option<String>,
}

/// `GET /editor/projects/{shortcode}/sections/{section}`.
pub(crate) async fn show(
    State(state): State<EditorState>,
    Authenticated(user): Authenticated,
    Path((shortcode, section_id)): Path<(String, String)>,
    Query(params): Query<ShowParams>,
) -> Response {
    let context = match context(&state, &user, &shortcode, &section_id, user.signed_out_at()).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let discarded = params
        .discarded_proposal
        .as_deref()
        .and_then(|id| discarded_proposal(&context, id));
    let notice = discarded.as_deref().map(page::Notice::ProposalDiscarded);
    render_page(
        &state,
        &user,
        &shortcode,
        &context,
        Rendering { notice, ..Rendering::default() },
    )
}

/// The field a search's `for` names, when it is a picker name this section renders: a
/// [`picker_root`] that is a field the reader's audience sees here and whose shape has an agent
/// picker.
fn picker_field(context: &Context<'_>, name: &str) -> Option<&'static registry::Field> {
    let root = picker_root(name)?;
    context
        .section
        .fields_for(context.audience)
        .find(|field| field.id == root)
        .filter(|field| field.shape.is_some_and(Shape::has_agent_picker))
}

/// `GET /editor/projects/{shortcode}/sections/{section}/agents?for=<picker>&q=<query>`: the results
/// of one type-ahead search, as the fragment the combobox's results container is morphed to.
///
/// Reads and never writes: a `GET` that wrote would be a `GET` nothing protects, and the draft's
/// `updated_at` must not move as a depositor types. It answers 200 for every `q`, a blank or
/// over-long one included. The reach, audience and shortcode checks are `show`'s, through
/// [`context`].
#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "project agent search",
        auth.actor = tracing::field::Empty,
        project.shortcode = tracing::field::Empty,
        form.section = tracing::field::Empty,
        form.picker = tracing::field::Empty,
    )
)]
pub(crate) async fn agent_search(
    State(state): State<EditorState>,
    Authenticated(user): Authenticated,
    Path((shortcode, section_id)): Path<(String, String)>,
    Query(params): Query<SearchParams>,
) -> Response {
    let span = tracing::Span::current();
    span.record("auth.actor", tracing::field::display(user.id));
    span.record("project.shortcode", tracing::field::display(&shortcode));
    span.record("form.section", tracing::field::display(&section_id));

    let context = match context(&state, &user, &shortcode, &section_id, user.signed_out_at()).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let Some((unique, field)) = params
        .r#for
        .as_deref()
        .and_then(|unique| picker_field(&context, unique).map(|field| (unique, field)))
    else {
        return crate::shell::not_found(&state, &user);
    };
    span.record("form.picker", tracing::field::display(unique));

    agent_search_response(unique, field, &context.draft, &context.agents, params.q.as_deref(), true)
}

/// The row prefix and list a vocabulary search's `for` names: `{field}.{key}.pick` for a field the
/// reader's audience sees in this section and [`vocabulary::list_for`] gives a list.
fn vocabulary_picker<'a>(context: &Context<'_>, name: &'a str) -> Option<(&'a str, vocabulary::List)> {
    let root = picker_root(name)?;
    let prefix = crate::form::widgets::pick_prefix(name)?;
    prefix.strip_prefix(root).filter(|key| key.len() > 1 && key.starts_with('.'))?;
    context.section.fields_for(context.audience).find(|field| field.id == root)?;
    Some((prefix, vocabulary::list_for(root)?))
}

/// `GET /editor/projects/{shortcode}/sections/{section}/vocabulary?for=<picker>&q=<query>`: the
/// results of one discipline, place or period search, as the fragment the combobox's results
/// container is morphed to.
///
/// Reads and never writes, like [`agent_search`], and answers 200 for every `q`. A `for` that is
/// not a vocabulary picker of this section is a 404.
#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "project vocabulary search",
        auth.actor = tracing::field::Empty,
        project.shortcode = tracing::field::Empty,
        form.section = tracing::field::Empty,
        form.picker = tracing::field::Empty,
    )
)]
pub(crate) async fn vocabulary_search(
    State(state): State<EditorState>,
    Authenticated(user): Authenticated,
    Path((shortcode, section_id)): Path<(String, String)>,
    Query(params): Query<SearchParams>,
) -> Response {
    let span = tracing::Span::current();
    span.record("auth.actor", tracing::field::display(user.id));
    span.record("project.shortcode", tracing::field::display(&shortcode));
    span.record("form.section", tracing::field::display(&section_id));

    let context = match context(&state, &user, &shortcode, &section_id, user.signed_out_at()).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let Some((name, prefix, list)) = params
        .r#for
        .as_deref()
        .and_then(|name| vocabulary_picker(&context, name).map(|(prefix, list)| (name, prefix, list)))
    else {
        return crate::shell::not_found(&state, &user);
    };
    span.record("form.picker", tracing::field::display(name));

    let results = crate::form::widgets::vocabulary_results(prefix, list, params.q.as_deref().unwrap_or_default());
    (StatusCode::OK, axum::response::Html(results.into_string())).into_response()
}

/// The sentence confirming that this project's proposal for `entity_id` was discarded, while that
/// still holds: the proposal the id resolves to is withdrawn, so a stale or bookmarked marker for a
/// proposal started again since confirms nothing. Named from the proposal's own payload, since a
/// withdrawn new entity no longer resolves through the agent scope.
fn discarded_proposal(context: &Context<'_>, entity_id: &str) -> Option<String> {
    let proposal = editor_core::proposals::proposal_for(&context.proposals, entity_id)?;
    if proposal.status != ProposalStatus::Withdrawn {
        return None;
    }
    let name = editor_core::agents::proposal_agent(&proposal)
        .map(|agent| agent.label)
        .filter(|label| !label.trim().is_empty() && label != entity_id);
    let noun = proposal.kind.label().to_lowercase();
    Some(match (proposal.operation, name) {
        (ProposalOperation::Change, Some(name)) => format!("Your proposed changes to {name} were discarded."),
        (ProposalOperation::Change, None) => format!("Your proposed changes to this {noun} were discarded."),
        (ProposalOperation::New, Some(name)) => format!("Your proposed new {noun} {name} was discarded."),
        (ProposalOperation::New, None) => format!("Your proposed new {noun} was discarded."),
    })
}

/// `POST /editor/projects/{shortcode}/sections/{section}` — save the draft,
/// submit it, or take a pending submission back.
///
/// One URL and one `GET` for all three, discriminated by the `intent` pair the
/// activated submit control carries — the same shape the review surface uses,
/// and for the same reason: a second write URL would need a `GET` of its own or
/// strand a refused write on a bare 405.
#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "project section action",
        auth.actor = tracing::field::Empty,
        project.shortcode = tracing::field::Empty,
        form.section = tracing::field::Empty,
        form.intent = tracing::field::Empty,
        form.outcome = tracing::field::Empty,
    )
)]
pub(crate) async fn act(
    State(state): State<EditorState>,
    Authenticated(user): Authenticated,
    Path((shortcode, section_id)): Path<(String, String)>,
    _: Enhanced,
    // Last, because it consumes the body. `Vec<(String, String)>` rather than a
    // struct: `serde_urlencoded` errors on a repeated key and cannot deserialize
    // a struct holding a `Vec` at all — see `editor_core::form`.
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    let span = tracing::Span::current();
    span.record("auth.actor", tracing::field::display(user.id));
    span.record("project.shortcode", tracing::field::display(&shortcode));
    span.record("form.section", tracing::field::display(&section_id));

    // Declared before the context so it outlives it: the context borrows it, so
    // that every render reached from here can preserve the editing state
    // without the body being threaded through each refusal.
    let body = FormBody::from_pairs(apply_picker_intents(pairs, |name| {
        registry::field(name).and_then(|field| field.shape)
    }));

    let mut context = match context(&state, &user, &shortcode, &section_id, user.signed_out_at()).await {
        Ok(context) => context,
        Err(response) => {
            span.record("form.outcome", "refused");
            return response;
        }
    };
    context.posted = Some(&body);
    // Anything this build does not know falls back to `save`: submit and
    // withdraw are not undoable by the depositor and a save is, so a body
    // naming an unknown verb must take the recoverable branch.
    let intent = match body.get(INTENT) {
        Some(page::SUBMIT) => Intent::Submit,
        Some(page::WITHDRAW) => Intent::Withdraw,
        Some(page::WITHDRAW_CONFIRM) => Intent::ConfirmWithdrawal,
        Some(page::DISCARD) => Intent::Discard,
        Some(page::DISCARD_CONFIRM) => Intent::ConfirmDiscard,
        Some(value) if page::changed_agent(value).is_some() => Intent::OpenSearch,
        Some(page::PROPOSE_PERSON) => Intent::ProposePerson,
        Some(page::PROPOSE_ORGANIZATION) => Intent::ProposeOrganization,
        // The entity rides in the value, so this matches the prefix rather than the whole
        // string; `page::PROPOSE_CHANGES`'s docs say why it is not a hidden input.
        Some(value) if page::proposed_entity(value).is_some() => Intent::ProposeChanges,
        _ => Intent::Save,
    };
    span.record("form.intent", tracing::field::display(intent.as_str()));
    // The autosave trigger has no submitter, so it alone posts no intent; see
    // `Rendering::keep_posted` and `Rendering::before_autosave` for what that changes.
    // A picker's choice, a vocabulary pick, an appended agent and a removed role keep the body too,
    // as the rest of the form may hold a row that is not storable yet. A change never reads this:
    // it is `Intent::OpenSearch`, which re-renders with the body before the save is rendered.
    let autosave = body.get(INTENT).is_none();
    let keep_posted = autosave || body.get(INTENT).is_some_and(page::keeps_posted);
    // Taken before the write below changes the draft.
    let before_autosave = autosave.then(|| context.draft.clone());

    if intent == Intent::Withdraw || intent == Intent::ConfirmWithdrawal {
        return withdraw(&state, &user, &shortcode, &context, intent).await;
    }

    // Before the lock check and before anything is applied: discarding is not a
    // write to the draft but the removal of it, so running the appliers first
    // would store a body only to delete it.
    if intent == Intent::Discard || intent == Intent::ConfirmDiscard {
        return discard(&state, &user, &shortcode, &context, intent).await;
    }

    // Re-checked here and not only when the form was rendered: the render is a
    // `GET`, so nothing stops a `POST` arriving without one — or arriving after
    // a reviewer picked the project up in the meantime.
    if context.locked.is_some() {
        span.record("form.outcome", "locked");
        tracing::info!("refused a write against a project that is in review");
        return refused(&shortcode, &context, SAVE_REFUSED_LOCKED);
    }

    // Before any applier runs, and on a save as much as a submit: an applier
    // silently truncates at `MAX_VALUES_PER_FIELD`, so deferring this to
    // submit would let an over-cap save store the truncated value and leave
    // submit looking at a draft already within the cap. Nothing is written on
    // this branch, which is what makes the refusal honest about "nothing was
    // saved".
    let over = over_cap(context.audience, context.section, &body);
    if !over.is_empty() {
        span.record("form.outcome", "over_cap");
        tracing::info!(fields.over_cap = over.len(), "refused a write carrying too many values");
        let errors: Vec<(String, String)> = over
            .iter()
            .map(|field| (field.id.to_string(), over_cap_message(field.label)))
            .collect();
        return refused_with(&shortcode, &context, WRITE_REFUSED_OVER_CAP, &errors);
    }

    // Did the draft move under this form? The draft is one row and `upsert` is last-write-wins, so
    // without this a save silently replaces work somebody else did while this form was open.
    // Refused **once**: the re-render carries what was typed and a refreshed baseline, so
    // saving again keeps this depositor's version.
    //
    // It closes the human-scale race — two people with the form open for
    // minutes — and not the instant between this read and the write below,
    // which needs a transaction rather than a baseline. Worth being exact
    // about, because the wider race is the one that actually loses work.
    if let Some(conflict) = changed_underneath(&context, &body) {
        span.record("form.outcome", "changed_underneath");
        tracing::info!("refused a write against a draft that changed underneath the form");
        // In memory only, and before rendering: a scalar control renders from
        // the draft, so without this the refusal would show the other person's
        // values under a notice saying the page still holds yours. Nothing is
        // stored, which is what makes "nothing has been saved just now" true.
        apply_posted(&mut context, &body);
        let rendering = Rendering {
            notice: Some(page::Notice::Changed { by: context.last_editor.as_deref(), at: &conflict }),
            keep_posted: true,
            before_autosave: before_autosave.as_ref(),
            ..Rendering::default()
        };
        return region(&shortcode, &context, rendering);
    }

    // Read off the body before the appliers run, which drop such a line. Only an explicit save or
    // submit: an autosave fires before the select is reached, and a picker's intent is not a save.
    let without_language = if matches!(intent, Intent::Save | Intent::Submit) && !keep_posted {
        lines_without_language(context.audience, context.section, |field| context.accepts(field), &body)
    } else {
        Vec::new()
    };

    let record = match apply_and_store(&state, &user, &shortcode, &mut context, &body).await {
        Ok(record) => record,
        Err(response) => return response,
    };

    // Render with the body: a redirect or a render without it would take the line off the screen.
    if !without_language.is_empty() {
        span.record("form.outcome", "language_missing");
        tracing::info!(
            fields.without_language = without_language.len(),
            "re-rendered a write carrying a line with no language"
        );
        let rendering = Rendering {
            notice: Some(if intent == Intent::Submit {
                page::Notice::Refused(SUBMIT_REFUSED_LANGUAGE)
            } else {
                page::Notice::Saved
            }),
            without_language: &without_language,
            keep_posted: true,
            focus_finding: true,
            ..Rendering::default()
        };
        return region(&shortcode, &context, rendering);
    }

    if intent == Intent::Save {
        span.record("form.outcome", "saved");
        tracing::info!("saved a project draft");
        return saved(
            &shortcode,
            &context,
            Rendering {
                keep_posted,
                before_autosave: before_autosave.as_ref(),
                ..Rendering::default()
            },
        );
    }

    // Opening a card's search stores the body exactly as a save does, so nothing typed is at risk,
    // and then re-renders it with the search open. It keeps the posted body, unlike a save: which
    // card is open lives only in the posted intent.
    if intent == Intent::OpenSearch {
        span.record("form.outcome", "searched");
        let rendering = Rendering { keep_posted: true, ..Rendering::default() };
        return region(&shortcode, &context, rendering);
    }

    // Same footing as submit below: the draft above is already written, so a proposal refused past
    // this point costs the depositor only the proposal, never whatever they just typed.
    if matches!(
        intent,
        Intent::ProposePerson | Intent::ProposeOrganization | Intent::ProposeChanges
    ) {
        return propose(&state, &user, &shortcode, &section_id, &context, &body, intent).await;
    }

    // The record's own timestamp rather than a second `Utc::now()`: the
    // submission and the draft write it came from must agree.
    let submitted_at = record.updated_at;
    submit(&state, &user, &shortcode, &context, &record, submitted_at).await
}

/// How long before the session ends a form starts saying so.
///
/// Half an hour: long enough to finish a paragraph and save, short enough that
/// the warning is not permanently on screen being ignored.
const SIGN_OUT_WARNING: chrono::Duration = chrono::Duration::minutes(30);

/// The deadline, if it is close enough to be worth telling a reader about.
fn nearly_signed_out(signed_out_at: DateTime<Utc>) -> Option<DateTime<Utc>> {
    (signed_out_at - Utc::now() <= SIGN_OUT_WARNING).then_some(signed_out_at)
}

/// When the stored draft is a different revision from the one this form was
/// rendered from, formatted for a reader.
///
/// `None` when they agree, when there is no stored draft, and when the body
/// carries no baseline at all. That last case is deliberate: a body with no
/// baseline was not posted from a form this service rendered, so there is no
/// revision it could have been looking at, and refusing it would protect
/// nothing. This is a courtesy between people rather than a control — the row
/// is still last-write-wins.
fn changed_underneath(context: &Context<'_>, body: &FormBody) -> Option<String> {
    let baseline = body.get(page::BASELINE)?;
    let record = context.record.as_ref()?;
    let stored = record.updated_at.to_rfc3339();
    (stored != baseline).then(|| crate::shell::format_instant(record.updated_at))
}

/// Apply the posted body to the **in-memory** draft, returning how many fields
/// it touched.
///
/// Split from the store beside it because one path needs exactly this and not
/// the write: a save refused because the draft changed underneath has to
/// re-render what the depositor typed, and a scalar control renders
/// from the draft rather than from the body — so without applying first, the
/// refusal would show the *other* person's values under a notice claiming the
/// page still holds yours.
fn apply_posted(context: &mut Context<'_>, body: &FormBody) -> usize {
    let mut applied = 0;
    for field in context.section.fields_for(context.audience) {
        // An accepted field is skipped here, which is the gate. Not rendering
        // its control stops an ordinary browser posting it; only this stops a
        // hand-built body, and the point of retaining per-field state is that an accepted
        // value cannot re-enter review altered.
        if context.accepts(field.id) {
            continue;
        }
        if let Some(shape) = field.shape {
            apply(shape, body, &mut context.draft, field.id);
            applied += 1;
        }
    }
    applied
}

/// Apply the posted body to the draft and write it, or the response that refuses
/// the write.
///
/// Shared by the save/submit handler and the row actions, which is what keeps a
/// row action from being a second, weaker write path: the accepted-field gate,
/// the `fields_for` audience gate, the `created_at` preservation and the
/// serialize/store refusals are all here, once.
///
/// The draft is written **before** submit validation runs, and on every intent.
/// A submit that stored only the submission would lose whatever was typed in the
/// same post if validation then refused it — and the draft is what the depositor
/// comes back to when RDU returns the project.
#[expect(
    clippy::result_large_err,
    reason = "the Err is the response the handler returns as-is, once per request"
)]
async fn apply_and_store(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    context: &mut Context<'_>,
    body: &FormBody,
) -> Result<DraftRecord, Response> {
    let span = tracing::Span::current();
    let applied = apply_posted(context, body);

    let now = Utc::now();
    let record = DraftRecord {
        shortcode: normalize_shortcode(shortcode),
        payload: match serde_json::to_string(&context.draft) {
            Ok(payload) => payload,
            Err(error) => {
                span.record("form.outcome", "serialize_failed");
                tracing::error!(error = %error, "a draft could not be serialized");
                return Err(refused(shortcode, context, SAVE_REFUSED_STORAGE));
            }
        },
        updated_by: Some(user.id),
        // Preserved from the stored row: "created" keeps meaning when the draft
        // was first saved rather than when it was last. The reviewer's note
        // needs no such care — it lives on the round, which nothing here
        // writes, so a save cannot disturb it.
        created_at: context.record.as_ref().map_or(now, |record| record.created_at),
        updated_at: now,
    };

    if let Err(error) = DraftRepository::upsert(&*state.editor, &record).await {
        span.record("form.outcome", "store_failed");
        tracing::error!(error = %error, "could not save a project draft");
        return Err(refused(shortcode, context, SAVE_REFUSED_STORAGE));
    }
    context.record = Some(record.clone());
    // Read after the write: a first draft turns an Online project into a Draft, and the
    // region renders the rail's state card from this context.
    context.project_state = match crate::handlers::projects::project_state(state, shortcode).await {
        Ok(project_state) => project_state,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read this project's state", &error)),
    };
    tracing::debug!(fields.applied = applied, "applied a posted form body");
    Ok(record)
}

/// `POST /editor/projects/{shortcode}/sections/{section}/fields/{field}/add` — one more
/// blank row.
///
/// The whole form body comes with it, because the tile's add control is a submit
/// button carrying a `formaction`. So nothing typed elsewhere is lost, and this
/// handler's job is only to save what arrived and re-render with one row more.
///
/// **The blank row is not stored.** `apply_multilingual_rows` drops a row with
/// no text in any language, and it must — a file full of empty objects is not
/// data. The extra row is a *rendering*, and it survives the next round trip
/// because the tile emits a hidden `{field}.row` for it, so the body carries
/// its key back. Nothing is held server-side between requests.
pub(crate) async fn add_row(
    State(state): State<EditorState>,
    Authenticated(user): Authenticated,
    Path((shortcode, section_id, field_id)): Path<(String, String, String)>,
    _: Enhanced,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    row_action(
        &state,
        &user,
        &shortcode,
        &section_id,
        &field_id,
        pairs,
        None,
        user.signed_out_at(),
    )
    .await
}

/// `POST /editor/projects/{shortcode}/sections/{section}/fields/{field}/{key}/remove` —
/// drop one row.
///
/// The key comes from the URL rather than from a submit button's name and value,
/// which is the tile's own decision and the right one: a form submitted
/// programmatically does not include the submitter's name and value unless it is
/// passed explicitly, so a named button's value could vanish.
pub(crate) async fn remove_row(
    State(state): State<EditorState>,
    Authenticated(user): Authenticated,
    Path((shortcode, section_id, field_id, key)): Path<(String, String, String, String)>,
    _: Enhanced,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    row_action(
        &state,
        &user,
        &shortcode,
        &section_id,
        &field_id,
        pairs,
        Some(&key),
        user.signed_out_at(),
    )
    .await
}

/// Add or remove a row: the two differ only in what they do to the posted body.
///
/// Removing drops the row's key from `{field}.row` **before** anything is
/// applied, so the applier simply does not see it and the stored list comes out
/// without it. That is the whole removal — there is no separate delete, which is
/// what keeps this in step with a save: one applier, one set of rules.
#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "project section row action",
        auth.actor = tracing::field::Empty,
        project.shortcode = tracing::field::Empty,
        form.section = tracing::field::Empty,
        form.field = tracing::field::Empty,
        form.outcome = tracing::field::Empty,
    )
)]
#[allow(clippy::too_many_arguments)]
async fn row_action(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    section_id: &str,
    field_id: &str,
    pairs: Vec<(String, String)>,
    removing: Option<&str>,
    signed_out_at: DateTime<Utc>,
) -> Response {
    let span = tracing::Span::current();
    span.record("auth.actor", tracing::field::display(user.id));
    span.record("project.shortcode", tracing::field::display(shortcode));
    span.record("form.section", tracing::field::display(section_id));
    span.record("form.field", tracing::field::display(field_id));

    let removed_at = removing.and_then(|key| FormBody::row_position(&pairs, field_id, key));
    let body = FormBody::from_pairs(match removing {
        Some(key) => FormBody::pairs_without_row(pairs, field_id, key),
        None => pairs,
    });

    let mut context = match context(state, user, shortcode, section_id, signed_out_at).await {
        Ok(context) => context,
        Err(response) => {
            span.record("form.outcome", "refused");
            return response;
        }
    };
    context.posted = Some(&body);

    // The field has to be one this reader may write in this section, checked
    // through `fields_for` like every other write: without it the URL is a way
    // to name an RDU-only or a display-only field.
    //
    // Whether the field has rows comes from `Shape::has_rows`, which is exhaustive, and not from
    // a list of shapes written out here. The renderer emits an add control for every row shape,
    // so an allowlist that misses one serves a `404` to a button the page itself drew.
    let Some(field) = context
        .section
        .fields_for(context.audience)
        .find(|field| field.id == field_id && field.shape.is_some_and(Shape::has_rows))
    else {
        span.record("form.outcome", "unknown_field");
        return crate::shell::not_found(state, user);
    };

    if context.locked.is_some() {
        span.record("form.outcome", "locked");
        return refused(shortcode, &context, SAVE_REFUSED_LOCKED);
    }

    let over = over_cap(context.audience, context.section, &body);
    if !over.is_empty() {
        span.record("form.outcome", "over_cap");
        let errors: Vec<(String, String)> = over
            .iter()
            .map(|field| (field.id.to_string(), over_cap_message(field.label)))
            .collect();
        return refused_with(shortcode, &context, WRITE_REFUSED_OVER_CAP, &errors);
    }

    if let Err(response) = apply_and_store(state, user, shortcode, &mut context, &body).await {
        return response;
    }

    span.record("form.outcome", if removing.is_some() { "row_removed" } else { "row_added" });
    let rendering = Rendering {
        adding_row: removing.is_none().then_some(field.id),
        removed_row: removed_at.map(|at| (field.id, at)),
        keep_posted: true,
        ..Rendering::default()
    };
    region(shortcode, &context, rendering)
}

/// What a `POST` to this route is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    Save,
    Submit,
    Withdraw,
    ConfirmWithdrawal,
    Discard,
    ConfirmDiscard,
    /// Open one agent card's search and re-render. Stores the posted body like a save, and
    /// changes nothing else.
    OpenSearch,
    /// Start a proposal for a new person.
    ProposePerson,
    /// Start a proposal for a new organisation.
    ProposeOrganization,
    /// Propose a change to an entity this project already references.
    ProposeChanges,
}

impl Intent {
    /// The span value. Not [`page`]'s constants: those are a wire vocabulary
    /// the browser sends, and an attribute keyed on them would report whatever
    /// a hand-built body typed. This reports what the server decided to do.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Submit => "submit",
            Self::Withdraw => "withdraw",
            Self::ConfirmWithdrawal => "withdraw-confirm",
            Self::Discard => "discard",
            Self::ConfirmDiscard => "discard-confirm",
            Self::OpenSearch => "change-agent",
            Self::ProposePerson => "propose-person",
            Self::ProposeOrganization => "propose-organization",
            Self::ProposeChanges => "propose-changes",
        }
    }
}

/// Record the draft as the project's pending submission.
///
/// The draft has already been written, so every branch here leaves the
/// depositor's work in place — a refusal costs them the submission, never the
/// editing.
async fn submit(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    context: &Context<'_>,
    record: &DraftRecord,
    now: DateTime<Utc>,
) -> Response {
    let span = tracing::Span::current();

    let published = context.published.as_ref();
    if let Err(refusal) = editor_core::submission::check(
        context.audience,
        &context.draft,
        &state.agents,
        &context.proposals,
        &state.temporal.periods,
        &state.temporal.enrichment,
        published,
    ) {
        return match refusal {
            SubmitRefusal::Unanswered(unanswered) => {
                span.record("form.outcome", "unanswered");
                tracing::info!(
                    fields.unanswered = unanswered.len(),
                    "refused a submission with unanswered required fields"
                );
                let errors: Vec<(String, String)> = unanswered
                    .iter()
                    .map(|field| (field.id.to_string(), UNANSWERED_MESSAGE.to_string()))
                    .collect();
                refused_with(shortcode, context, SUBMIT_REFUSED_UNANSWERED, &errors)
            }
            SubmitRefusal::Incomplete(error) => {
                span.record("form.outcome", "incomplete");
                tracing::info!(error = %error, "refused a submission whose draft is not a complete project");
                refused_with(shortcode, context, SUBMIT_REFUSED_INCOMPLETE, &[])
            }
            SubmitRefusal::UnknownAgent(unknown) => {
                span.record("form.outcome", "unknown_agent");
                tracing::info!(
                    fields.unknown_agents = unknown.len(),
                    "refused a submission with an unresolvable agent"
                );
                let errors: Vec<(String, String)> = unknown
                    .iter()
                    .map(|(field, id)| (field.id.to_string(), unknown_agent_message(id)))
                    .collect();
                refused_with(shortcode, context, SUBMIT_REFUSED_UNKNOWN_AGENT, &errors)
            }
            SubmitRefusal::ProposalIncomplete(problems) => {
                let proposal_findings: Vec<(String, ProposalKind, String)> = problems
                    .into_iter()
                    .map(|problem| {
                        (
                            problem.entity_id,
                            problem.kind,
                            proposal_fault_message(problem.kind, problem.fault),
                        )
                    })
                    .collect();
                span.record("form.outcome", "proposal_incomplete");
                tracing::info!(
                    proposals.findings = proposal_findings.len(),
                    "refused a submission with an unfinished entity proposal"
                );
                refused_with_proposal_findings(shortcode, context, &proposal_findings)
            }
            SubmitRefusal::Sentinel(sentinels) => {
                span.record("form.outcome", "sentinel");
                tracing::info!(
                    fields.sentinel = sentinels.len(),
                    "refused a submission holding a typed placeholder sentinel"
                );
                let errors: Vec<(String, String)> = sentinels
                    .iter()
                    .map(|field| (field.id.to_string(), SENTINEL_MESSAGE.to_string()))
                    .collect();
                refused_with(shortcode, context, SUBMIT_REFUSED_SENTINEL, &errors)
            }
            SubmitRefusal::Format(findings) => {
                span.record("form.outcome", "format");
                tracing::info!(
                    fields.format = findings.len(),
                    "refused a submission holding a value without its format or over its limit"
                );
                // Each field once, unless this section shows the finding at its control. One RDU
                // accepted renders as text with no control, so it gets the error here too.
                let shown: Vec<&str> = context
                    .section
                    .fields_for(context.audience)
                    .map(|field| field.id)
                    .filter(|id| !context.accepts(id))
                    .collect();
                let mut errors: Vec<(String, String)> = Vec::new();
                for finding in findings.iter().filter(|finding| !shown.contains(&finding.field.id)) {
                    if !errors.iter().any(|(named, _)| named == finding.field.id) {
                        let message = match finding.kind {
                            FindingKind::Format(_) => FORMAT_FIELD_MESSAGE.to_string(),
                            FindingKind::TooLong { .. } => crate::form::widgets::finding_message(finding).into_owned(),
                        };
                        errors.push((finding.field.id.to_string(), message));
                    }
                }
                let rendering = Rendering {
                    notice: Some(page::Notice::Refused(SUBMIT_REFUSED_FORMAT)),
                    errors: &errors,
                    keep_posted: true,
                    focus_finding: true,
                    ..Rendering::default()
                };
                region(shortcode, context, rendering)
            }
            SubmitRefusal::UnlistedLanguage(unlisted) => {
                span.record("form.outcome", "unlisted_language");
                tracing::info!(
                    fields.unlisted_languages = unlisted.len(),
                    "refused a submission with a data language the list does not know"
                );
                let errors: Vec<(String, String)> = unlisted
                    .iter()
                    .map(|(field, value)| (field.id.to_string(), unlisted_language_message(value)))
                    .collect();
                refused_with(shortcode, context, SUBMIT_REFUSED_UNLISTED_LANGUAGE, &errors)
            }
            SubmitRefusal::Invalid(unresolved) => {
                span.record("form.outcome", "invalid");
                tracing::info!(
                    fields.invalid = unresolved.len(),
                    "refused a submission with unresolvable periods"
                );
                let errors: Vec<(String, String)> = unresolved
                    .iter()
                    .map(|entry| (entry.field_path(), unresolved_message(&entry.name)))
                    .collect();
                refused_with(shortcode, context, SUBMIT_REFUSED_INVALID, &errors)
            }
            SubmitRefusal::Unchanged => {
                span.record("form.outcome", "unchanged");
                tracing::info!("refused a submission identical to the published project");
                refused_with(shortcode, context, SUBMIT_REFUSED_UNCHANGED, &[])
            }
        };
    }

    let submission = Submission {
        id: Uuid::new_v4(),
        shortcode: record.shortcode.clone(),
        // The draft as it now stands, copied rather than referenced: the
        // depositor keeps editing their draft the moment RDU returns the
        // project, and a review has to be against what was sent.
        payload: record.payload.clone(),
        state: SubmissionState::Submitted,
        submitted_by: Some(user.id),
        submitted_at: now,
        reviewed_by: None,
        reviewed_at: None,
        reviewer_note: None,
        review_state: carried_state(&context.rounds, &context.draft),
    };

    match SubmissionRepository::create(&*state.editor, &submission).await {
        Ok(()) => {
            span.record("form.outcome", "submitted");
            tracing::info!(
                submission.id = %submission.id,
                auth.groups = %user.actor.groups,
                "recorded a pending submission"
            );
            phase_changed(state, user, shortcode, context.section.id, context, page::Notice::Submitted).await
        }
        // The unique index on `shortcode`: a submission was made for this
        // project between the read that rendered the form and this write.
        // Reported rather than replacing the first, which is what the
        // "one pending submission per project" constraint is for.
        Err(RepositoryError::Conflict { .. }) => {
            span.record("form.outcome", "already_pending");
            tracing::info!("refused a second pending submission for one project");
            refused_with(shortcode, context, SUBMIT_REFUSED_RACED, &[])
        }
        Err(error) => {
            span.record("form.outcome", "store_failed");
            tracing::error!(error = %error, "could not record a pending submission");
            refused_with(shortcode, context, SUBMIT_REFUSED_STORAGE, &[])
        }
    }
}

/// The round a resubmission answers (`review::previous_round`), read by submit and by the review
/// page. One that cannot be parsed answers `None`, logged: nothing carries over and the reviewer
/// decides those fields again, never a refused submit or page.
pub(crate) fn answered_round(rounds: &[ReviewRound]) -> Option<RoundReview> {
    previous_round(rounds).unwrap_or_else(|error| {
        tracing::error!(error = %error, "the round a resubmission answers could not be read; nothing carries over");
        None
    })
}

/// A new submission's initial review state: the Accepts it carries from the round it answers
/// (`review::carried_over`), `None` when nothing carries. The review handler's `record` writes it
/// from then on.
fn carried_state(rounds: &[ReviewRound], resubmitted: &ProjectDraft) -> Option<String> {
    let previous = answered_round(rounds)?;
    let carried = carried_over(&previous, resubmitted);
    if carried.is_empty() {
        return None;
    }
    match serde_json::to_string(&carried) {
        Ok(stored) => Some(stored),
        Err(error) => {
            tracing::error!(error = %error, "carried-over decisions could not be serialized; nothing carries over");
            None
        }
    }
}

/// Start an entity proposal, or refuse without creating one.
///
/// The draft has already been written by the time this runs — `act` saves the posted body before
/// dispatching on intent, on this path exactly as it does on submit — so a refusal here costs the
/// depositor only the proposal, never whatever they just typed.
#[allow(clippy::too_many_arguments)]
async fn propose(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    section_id: &str,
    context: &Context<'_>,
    body: &FormBody,
    intent: Intent,
) -> Response {
    let span = tracing::Span::current();
    let now = Utc::now();

    let outcome = match intent {
        Intent::ProposePerson | Intent::ProposeOrganization => {
            let kind = if intent == Intent::ProposePerson {
                ProposalKind::Person
            } else {
                ProposalKind::Organization
            };
            let proposal = EntityProposal {
                id: Uuid::new_v4(),
                shortcode: normalize_shortcode(shortcode),
                // Allocated by `create_new` inside its write transaction; computing it here races
                // other proposals of this kind.
                entity_id: String::new(),
                kind,
                operation: ProposalOperation::New,
                payload: "{}".to_string(),
                status: ProposalStatus::Draft,
                proposed_by: Some(user.id),
                created_at: now,
                updated_at: now,
                decision: None,
                decided_by: None,
                decided_at: None,
                retired_at: None,
            };
            let published_floor = state.agents.highest_id_number(kind);
            EntityProposalRepository::create_new(&*state.editor, &proposal, published_floor)
                .await
                .map(|created| (created.entity_id, kind))
        }
        Intent::ProposeChanges => {
            // Both "no id was posted" and "the posted id resolves to nobody" are the same refusal:
            // either way there is nothing this project may propose a change to.
            //
            // The id comes from the intent value, which is the activated button's — so it names
            // the row that was clicked and no other. Read from a shared hidden input it named
            // whichever resolved row happened to render first.
            let resolved = body
                .get(INTENT)
                .and_then(page::proposed_entity)
                .and_then(|(field, id)| context.agents.get(id).map(|agent| (field, id, agent)));
            let Some((field, entity_id, agent)) = resolved else {
                span.record("form.outcome", "propose_unresolved_entity");
                tracing::info!("refused a change proposal naming no resolvable entity");
                return refused(shortcode, context, PROPOSE_REFUSED_UNKNOWN_ENTITY);
            };
            let origin = Origin::parse(context.audience, Some(section_id), Some(field));
            // This project's live proposal for the entity, a change or the new entity itself, is
            // what the depositor asked to open: the index allows one per entity, so starting a
            // second would only be refused.
            if context
                .proposals
                .iter()
                .any(|proposal| proposal.is_live() && proposal.entity_id == entity_id)
            {
                span.record("form.outcome", "proposal_opened");
                return navigate(&entity_url(shortcode, entity_id, origin));
            }
            let kind = ProposalKind::from(agent.kind);
            // `published_body` and not "whatever this scope resolves": a proposal must be seeded
            // from the published entity, never from another proposal's payload. The agent resolved
            // above, and only the published store answers `seed_payload`, so a `None` here means
            // the id resolved through a proposal rather than a file — which `create_change` has
            // nothing to change.
            let Some(seed) = context.agents.seed_payload(entity_id) else {
                span.record("form.outcome", "unknown_entity");
                tracing::info!(proposal.entity_id = %entity_id, "refused a change to an unpublished entity");
                return refused(shortcode, context, PROPOSE_REFUSED_UNKNOWN_ENTITY);
            };
            let proposal = EntityProposal {
                id: Uuid::new_v4(),
                shortcode: normalize_shortcode(shortcode),
                entity_id: entity_id.to_string(),
                kind,
                operation: ProposalOperation::Change,
                // Seeded with the whole published entity, `id` stripped. Not a nicety: accepting
                // this proposal writes its payload as the entity file, so a payload holding only
                // the members a form renders would silently drop `affiliations`, `sameAs`,
                // `email`, `alternativeName`, `canton` and `additional`. This is the property
                // `ProjectDraft` gives a project — carry every member the editor does not manage,
                // unchanged — and an entity needs it for the same reason.
                //
                // `seed_payload` is what removes `id`; see its docs and `EntityProposal::payload`
                // for why the payload must not carry one.
                payload: seed.to_string(),
                status: ProposalStatus::Draft,
                proposed_by: Some(user.id),
                created_at: now,
                updated_at: now,
                decision: None,
                decided_by: None,
                decided_at: None,
                retired_at: None,
            };
            match EntityProposalRepository::create_change(&*state.editor, &proposal).await {
                Ok(()) => {
                    span.record("form.outcome", "proposed");
                    tracing::info!(proposal.entity_id = %entity_id, proposal.kind = %kind, "started an entity proposal");
                    return navigate(&entity_url(shortcode, entity_id, origin));
                }
                Err(error) => Err(error),
            }
        }
        _ => unreachable!("propose is dispatched to only for the three propose intents"),
    };

    match outcome {
        Ok((entity_id, kind)) => {
            span.record("form.outcome", "proposed");
            tracing::info!(proposal.entity_id = %entity_id, proposal.kind = %kind, "started an entity proposal");
            proposed(state, user, shortcode, section_id, context, kind, &entity_id).await
        }
        // A refusal, not a 500. The intent says which unique index fired:
        // `entity_proposals_live_per_entity` for `ProposeChanges` (a concurrent request started
        // one after this one read the proposals; a second press opens the first, above),
        // `entity_proposals_allocated_id` for the other two (an allocation race).
        Err(RepositoryError::Conflict { .. }) => {
            span.record("form.outcome", "propose_conflict");
            let message = if intent == Intent::ProposeChanges {
                PROPOSE_REFUSED_ALREADY_LIVE
            } else {
                PROPOSE_REFUSED_RACED
            };
            tracing::info!("refused a proposal that raced an existing one");
            refused(shortcode, context, message)
        }
        Err(error) => {
            span.record("form.outcome", "store_failed");
            tracing::error!(error = %error, "could not record an entity proposal");
            refused(shortcode, context, PROPOSE_REFUSED_STORAGE)
        }
    }
}

/// Answer a started new entity proposal by re-rendering the section with a notice that links to
/// it. A new person or organisation stays on the section, unlike a change, which opens the entity
/// form ([`navigate`]): its id is what the depositor chooses next in the search they started it
/// from.
#[allow(clippy::too_many_arguments)]
async fn proposed(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    section_id: &str,
    context: &Context<'_>,
    kind: ProposalKind,
    entity_id: &str,
) -> Response {
    let notice = page::Notice::Proposed { kind, entity_id };
    let signed_out_at = context.signed_out_at;
    // Re-resolved like `phase_changed`, so the picker and the proposals summary this same render
    // shows already carry what was just started — without it a depositor could not yet name the id
    // they just allocated anywhere else on the page they are looking at.
    let rendering = Rendering { notice: Some(notice), ..Rendering::default() };
    match self::context(state, user, shortcode, section_id, signed_out_at).await {
        Ok(fresh) => region(shortcode, &fresh, rendering),
        // The write landed; only the re-read did not, so the region is rendered from what is
        // already in hand.
        Err(_) => region(shortcode, context, rendering),
    }
}

/// Discard the draft, or show the confirmation that posts it.
///
/// The only thing in the service that removes a draft: a review that rejects
/// one and a depositor who withdraws a submission both **keep** it, so without
/// this an abandoned draft sits in RDU's list for good, and a project hand-edited
/// outside the editor keeps a stale draft shadowing it.
///
/// Removing the draft is not the same as removing the project. The published
/// metadata is untouched, and the form re-opens pre-filled from it —
/// which is why the control and the confirmation both say "discard" rather than
/// "delete".
async fn discard(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    context: &Context<'_>,
    intent: Intent,
) -> Response {
    let span = tracing::Span::current();

    // Nothing stored: the form is already showing published metadata, so there
    // is nothing to discard and the control is not offered. Only a hand-built
    // body or a stale page reaches this.
    if context.record.is_none() {
        span.record("form.outcome", "gone");
        tracing::info!("refused a discard of a project with no draft");
        return refused_with(shortcode, context, DISCARD_REFUSED_GONE, &[]);
    }
    if context.is_created_seed(shortcode) {
        span.record("form.outcome", "gone");
        tracing::info!("refused a discard of a created project that holds only its seed");
        return refused_with(shortcode, context, DISCARD_REFUSED_SEED, &[]);
    }

    // Re-checked here as well as when the form was rendered, for the reason the
    // save path re-checks it: the render is a `GET`, so nothing stops a `POST`
    // arriving without one, or arriving after a reviewer picked the project up.
    // The draft is what the depositor comes back to when RDU returns the
    // project, so it must not vanish from under a live review.
    if context.locked.is_some() {
        span.record("form.outcome", "locked");
        tracing::info!("refused a discard against a project that is in review");
        return refused_with(shortcode, context, DISCARD_REFUSED_LOCKED, &[]);
    }

    if intent == Intent::ConfirmDiscard {
        span.record("form.outcome", "confirming");
        return confirming(shortcode, context, page::Confirmation::Discard);
    }

    // A created project is reseeded rather than left without a draft: its shortcode, `id`, `pid`
    // and citation are display-only, so nobody could enter them again.
    let discarded = match context.created_seed(shortcode) {
        Some(seed) => {
            let now = Utc::now();
            let reseeded = DraftRecord {
                shortcode: normalize_shortcode(shortcode),
                payload: serde_json::to_string(&seed).expect("a draft always serializes"),
                updated_by: Some(user.id),
                created_at: now,
                updated_at: now,
            };
            DraftRepository::upsert(&*state.editor, &reseeded).await
        }
        // `false` means it went between the read above and this write, which is
        // the outcome the depositor asked for either way.
        None => DraftRepository::delete(&*state.editor, &normalize_shortcode(shortcode))
            .await
            .map(|_| ()),
    };
    match discarded {
        Ok(()) => {
            span.record("form.outcome", "discarded");
            tracing::info!(auth.groups = %user.actor.groups, "discarded a project draft");
            phase_changed(state, user, shortcode, context.section.id, context, page::Notice::Discarded).await
        }
        Err(error) => {
            span.record("form.outcome", "store_failed");
            tracing::error!(error = %error, "could not discard a project draft");
            refused_with(shortcode, context, DISCARD_REFUSED_STORAGE, &[])
        }
    }
}

/// Take a pending submission back, or show the confirmation that
/// posts it.
///
/// The form is read-only while a submission is pending, so this is the one
/// write here that runs *because* the project is locked rather than in spite of
/// it.
async fn withdraw(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    context: &Context<'_>,
    intent: Intent,
) -> Response {
    let span = tracing::Span::current();

    // No pending submission: it was reviewed or withdrawn while this page was
    // open. The terminal-state guard would say the same, but saying it here
    // avoids inventing a round id for a transition that cannot happen.
    let Some(submission) = context.pending_submission() else {
        span.record("form.outcome", "gone");
        tracing::info!("refused a withdrawal of a submission that is no longer pending");
        return refused_with(shortcode, context, WITHDRAW_REFUSED_GONE, &[]);
    };

    if intent == Intent::ConfirmWithdrawal {
        span.record("form.outcome", "confirming");
        return confirming(shortcode, context, page::Confirmation::Withdrawal);
    }

    let round = ReviewRound {
        id: Uuid::new_v4(),
        shortcode: submission.shortcode.clone(),
        submission_id: submission.id,
        outcome: ReviewOutcome::Withdrawn,
        // Nobody to address: the person who withdrew it is the person who would
        // read the note.
        note: None,
        // Whatever a reviewer had recorded, kept as evidence rather than
        // dropped — it is the only remaining answer to what had been decided on
        // a submission the depositor then took back.
        review_state: submission.review_state.clone(),
        submitted_payload: Some(submission.payload.clone()),
        actor: Some(user.id),
        at: Utc::now(),
    };

    match ReviewRoundRepository::discard(&*state.editor, submission.id, &round).await {
        Ok(Transition::Applied) => {
            span.record("form.outcome", "withdrawn");
            tracing::info!(submission.id = %submission.id, "withdrew a pending submission");
            phase_changed(state, user, shortcode, context.section.id, context, page::Notice::Withdrawn).await
        }
        Ok(Transition::AlreadyReviewed) => {
            span.record("form.outcome", "gone");
            tracing::info!("a withdrawal lost the race with a review");
            refused_with(shortcode, context, WITHDRAW_REFUSED_GONE, &[])
        }
        Err(error) => {
            span.record("form.outcome", "store_failed");
            tracing::error!(error = %error, "could not withdraw a pending submission");
            refused_with(shortcode, context, WITHDRAW_REFUSED_STORAGE, &[])
        }
    }
}

/// A successful save: the region, rendered as `rendering` with the saved notice.
fn saved(shortcode: &str, context: &Context<'_>, rendering: Rendering<'_>) -> Response {
    region(shortcode, context, Rendering { notice: Some(page::Notice::Saved), ..rendering })
}

/// A write that moved the project between phases: a submission recorded, one
/// taken back, or a draft discarded.
///
/// **Re-resolves the request first**: submitting locks every field and
/// withdrawing unlocks them, so the context that answered the `POST` describes
/// the phase that has just ended. Overriding two of its fields would leave the
/// rest — `may_withdraw`, the accepted set, the round — describing the old one,
/// silently.
async fn phase_changed(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    section_id: &str,
    context: &Context<'_>,
    notice: page::Notice<'_>,
) -> Response {
    // The re-resolve below needs the same deadline the request came in with;
    // taking it off the context rather than as an argument keeps it in step
    // with whatever `context()` was given.
    let signed_out_at = context.signed_out_at;
    match self::context(state, user, shortcode, section_id, signed_out_at).await {
        Ok(fresh) => region(shortcode, &fresh, Rendering { notice: Some(notice), ..Rendering::default() }),
        // The write landed; only the re-read did not. Loading the section is the fail-safe
        // answer: the browser finds the new phase there, where a refusal would report a failure
        // that did not happen.
        Err(_) => navigate(&format!("{EDITOR}/projects/{shortcode}/sections/{}", context.section.id)),
    }
}

/// The withdrawal or discard confirmation, rendered over the read-only form.
fn confirming(shortcode: &str, context: &Context<'_>, which: page::Confirmation) -> Response {
    region(
        shortcode,
        context,
        Rendering { confirming: Some(which), ..Rendering::default() },
    )
}

/// A refused save, re-rendered with what was typed still in the form.
fn refused(shortcode: &str, context: &Context<'_>, message: &str) -> Response {
    refused_with(shortcode, context, message, &[])
}

/// A refused write, with any field-level errors beside the controls they name.
///
/// Re-rendered in place: the invalid values are exactly what the depositor has to see to fix
/// them.
fn refused_with(shortcode: &str, context: &Context<'_>, message: &str, errors: &[(String, String)]) -> Response {
    let rendering = Rendering {
        notice: Some(page::Notice::Refused(message)),
        errors,
        // A refusal re-renders what was typed, which for a repeatable field
        // includes a row that has been added but not filled in.
        keep_posted: true,
        ..Rendering::default()
    };
    region(shortcode, context, rendering)
}

/// A submission refused because one of this project's own proposals is not finished yet.
///
/// Its own function rather than another `refused_with` argument: every other call site passes an
/// empty proposal-findings slice, and a ninth optional-shaped parameter next to `errors` is exactly
/// the kind of adjacent-arguments mistake this file's own `Rendering` struct exists to rule out.
fn refused_with_proposal_findings(
    shortcode: &str,
    context: &Context<'_>,
    findings: &[(String, ProposalKind, String)],
) -> Response {
    let rendering = Rendering {
        notice: Some(page::Notice::Refused(SUBMIT_REFUSED_PROPOSAL_INCOMPLETE)),
        proposal_findings: findings,
        keep_posted: true,
        ..Rendering::default()
    };
    region(shortcode, context, rendering)
}

/// What a rendering adds on top of the resolved request.
///
/// A struct rather than four arguments: three of them are `Option`s of similar
/// types and the fourth is a `bool`, which is exactly the set a positional list
/// lets a call site scramble silently. `Default` is "nothing to report", which
/// is what a plain `GET` renders.
#[derive(Default)]
struct Rendering<'a> {
    notice: Option<page::Notice<'a>>,
    errors: &'a [(String, String)],
    /// Findings against this project's own live proposals (`editor_core::submission::check`), each
    /// keyed by which proposal and what needs finishing.
    ///
    /// A parallel channel to `errors` rather than sharing it: a proposal is not a registry field,
    /// so `errors_elsewhere`'s field-id lookup would resolve to nothing and silently drop every
    /// one of these.
    proposal_findings: &'a [(String, ProposalKind, String)],
    confirming: Option<page::Confirmation>,
    /// The field one more blank row was just asked for.
    adding_row: Option<&'a str>,
    /// The field a Remove just dropped a row from, and that row's position.
    removed_row: Option<(&'a str, usize)>,
    /// Whether this render must preserve the posted editing state.
    ///
    /// Set for a refusal, a row action, an agent picker's choice, add or role removal and an
    /// autosave, and deliberately **not** for an explicit save: a save commits every row with
    /// any text in it, and a row that still has none is not data, so dropping it is the
    /// point rather than a loss. An autosave is the exception because it fires mid-edit: a row
    /// whose variant was just chosen holds nothing storable yet.
    keep_posted: bool,
    /// On the autosave's render, the draft as it stood before that write. The
    /// autosave fires as a depositor moves on from a control, so it flags no value
    /// typed since: a control keeps a finding only if its value was already stored,
    /// failing, before the write. Rows match stored values by value, so a value typed
    /// into a row that equals one the field already held failing is flagged too.
    before_autosave: Option<&'a ProjectDraft>,
    /// Whether the first control holding a finding takes focus: set by the format refusal and by
    /// a write carrying a line with no language, whose fix is at that control.
    focus_finding: bool,
    without_language: &'a [LineWithoutLanguage],
}

/// The section region, as a write's implicit `datastar-patch-elements`.
///
/// 200 always: Datastar processes a response body only on a 200, so a status
/// carrying the refusal would lose the message it is carrying.
fn region(shortcode: &str, context: &Context<'_>, rendering: Rendering<'_>) -> Response {
    let stored = stored_of(context);
    let view = view(shortcode, context, &stored, rendering);
    (StatusCode::OK, axum::response::Html(page::region(&view).into_string())).into_response()
}

/// The whole page, inside the document shell.
fn render_page(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    context: &Context<'_>,
    rendering: Rendering<'_>,
) -> Response {
    let stored = stored_of(context);
    let view = view(shortcode, context, &stored, rendering);
    // Also said in the title: a live region filled at page load is not reliably
    // announced (see `pages::section`).
    let prefix = view.title_prefix();
    // The published name in the tab title where there is one: a browser with
    // eleven tabs open shows about twenty characters, and five of them being
    // "Proje" helps nobody.
    let title = match context.name() {
        Some(name) => format!("{} — {name} — DaSCH Metadata Editor", context.section.title),
        None => format!("{} — Project {shortcode} — DaSCH Metadata Editor", context.section.title),
    };
    let title = match prefix {
        Some(prefix) => format!("{prefix} — {title}"),
        None => title,
    };
    crate::shell::render(state, &title, StatusCode::OK, Some(user), page::page(&view))
}

/// What the stored draft row contributes to a rendering: when it was last
/// written, for a reader, and which revision that is, for the form to post back.
///
/// One struct rather than two `Option<String>` arguments: both are derived from
/// the same row and adjacent optionals of one type are silently swappable —
/// which here would show a depositor an RFC 3339 timestamp and post a
/// human-formatted one as the revision, so every save would report a conflict.
struct Stored {
    /// Formatted for a reader.
    saved_at: Option<String>,
    /// When this reader's session ends, formatted, and only when that is close
    /// enough to be worth saying.
    signed_out_at: Option<String>,
    /// The same instant as RFC 3339, which is what [`page::BASELINE`] carries.
    /// Machine-readable on purpose: it is compared, never shown.
    baseline: Option<String>,
}

fn stored_of(context: &Context<'_>) -> Stored {
    Stored {
        saved_at: context
            .record
            .as_ref()
            .map(|record| crate::shell::format_instant(record.updated_at)),
        baseline: context.record.as_ref().map(|record| record.updated_at.to_rfc3339()),
        signed_out_at: nearly_signed_out(context.signed_out_at).map(crate::shell::format_instant),
    }
}

fn view<'a>(
    shortcode: &'a str,
    context: &'a Context<'a>,
    stored: &'a Stored,
    rendering: Rendering<'a>,
) -> page::SectionView<'a> {
    let posted = rendering.keep_posted.then_some(context.posted).flatten();
    // From the draft at every render rather than from the write, so a reload's
    // `GET` and the patched region show the same findings. The one exception is the
    // autosave's render, which hides a finding on a value typed since the last write;
    // a `GET` or a reload of the same draft shows it.
    let fields = || context.section.fields_for(context.audience);
    let published = context.published.as_ref();
    // A save or submit flags every line with no language; any other render that keeps the body
    // keeps the flags on lines still without one, so the autosave the save's click set off does
    // not clear them.
    let without_language = match (rendering.without_language, posted) {
        ([], Some(body)) => {
            lines_still_without_language(context.audience, context.section, |field| context.accepts(field), body)
        }
        (lines, _) => lines.to_vec(),
    };
    let mut format_findings = format::findings(fields(), &context.draft, posted, published);
    if let Some(before) = rendering.before_autosave {
        let shown = format::findings(fields(), before, posted, published);
        format_findings.retain(|finding| shown.iter().any(|earlier| earlier.control == finding.control));
    }
    // The rest of what submit's format check refuses, for the saved notice to count and
    // link. From the stored draft, so each control is named as that section's `GET`
    // names it; a save here cannot change another section's values.
    let findings_elsewhere = match rendering.notice {
        Some(page::Notice::Saved) => registry::sections_for(context.audience)
            .filter(|section| section.id != context.section.id)
            .flat_map(|section| {
                let fields = || section.fields_for(context.audience);
                format::findings(fields(), &context.draft, None, published)
                    .into_iter()
                    .map(move |finding| (section, finding))
            })
            .collect(),
        _ => Vec::new(),
    };
    page::SectionView {
        shortcode,
        project_name: context.name(),
        created: context.created.is_some(),
        state: context.project_state,
        section: context.section,
        audience: context.audience,
        draft: &context.draft,
        locked: context.locked,
        awaiting_release: context.awaiting_release,
        review: context.returned(),
        // RDU too, not only the assigned depositors: `may_reach` is already
        // true for every project for an RDU account, and a submission nobody
        // can take back is one only a reject can clear. The same predicate the
        // write applies, so the control is never offered where it is refused.
        may_withdraw: context.pending_submission().is_some(),
        // A draft to discard, and no live review to pull it out from under.
        // Both halves matter: without a draft the form already shows published
        // metadata, and while a submission is pending the draft is what the
        // depositor comes back to.
        may_discard: context.record.is_some() && context.locked.is_none() && !context.is_created_seed(shortcode),
        confirming: rendering.confirming,
        errors: rendering.errors,
        proposal_findings: rendering.proposal_findings,
        proposals: &context.proposals,
        round: context.round.as_ref().map(|round| page::RoundSummary {
            outcome: round.outcome,
            note: round.note.as_deref(),
            at: &round.at,
            substitutions: &round.substitutions,
            recorded: round.recorded,
        }),
        saved_at: stored.saved_at.as_deref(),
        last_editor: context.last_editor.as_deref(),
        // The revision this render is of, so a save posted from it can tell
        // whether the draft moved underneath. Refreshed on every render,
        // including the one that reports a conflict — otherwise a depositor who
        // decides to keep their version would be refused for ever.
        baseline: stored.baseline.as_deref(),
        signed_out_at: stored.signed_out_at.as_deref(),
        notice: rendering.notice,
        agents: Some(&context.agents),
        posted,
        format_findings,
        findings_elsewhere,
        submitted: context.posted,
        adding_row: rendering.adding_row,
        removed_row: rendering.removed_row,
        focus_finding: rendering.focus_finding,
        without_language,
        rows_action: format!("{EDITOR}/projects/{shortcode}/sections/{}/fields", context.section.id),
    }
}

const SURFACE: StorageSurface = StorageSurface {
    log: "the project form could not reach storage",
    noun: "form",
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::Request;
    use editor_core::canonical::{write_draft, write_project};
    use editor_core::form::registry::SHORT_DESCRIPTION_MAX;
    use editor_core::published::PublishedProjects;
    use editor_core::repository::ApprovedRecordRepository;
    use editor_core::review::{Decision, ReviewState};
    use editor_core::status::ProjectState;
    use editor_ports::Group;
    use editor_store::test_support::{Faults, FaultyStore};
    use serde_json::{json, Value};
    use shared_metadata::project::ProjectRaw;
    use tower::ServiceExt;

    use super::*;
    use crate::fixtures::{
        a_session, a_user, body_string, get, location, open_test_db, post, state_over, test_app, test_state,
        with_cookie, TestState,
    };
    use crate::handlers::DATASTAR_REQUEST;
    use crate::state_badge::state_badge;

    /// Percent-encode a form value.
    ///
    /// Delegates to `fixtures`' encoder rather than keeping a second one. A second encoder
    /// that missed a character silently truncates a posted value and compares the truncation
    /// against the file: a draft revision reads `…45.345567+00:00`, so an unescaped `+` arrives
    /// as a space and a baseline compares unequal to itself.
    fn urlencoding(value: &str) -> String {
        crate::fixtures::urlencode(value)
    }

    const OVERVIEW: &str = "/editor/projects/0801d/sections/overview";

    async fn as_session(app: &axum::Router, request: Request<Body>, session: &str) -> axum::response::Response {
        app.clone()
            .oneshot(with_cookie(request, crate::fixtures::SESSION, session))
            .await
            .expect("the request should complete")
    }

    /// The same `POST`, as the Datastar bundle sends it.
    fn enhanced(uri: &str, form: &str) -> Request<Body> {
        let mut request = post(uri, form);
        request
            .headers_mut()
            .insert(DATASTAR_REQUEST, "true".parse().expect("a header value"));
        request
    }

    #[tokio::test]
    async fn a_write_without_the_datastar_header_applies_nothing_and_returns_to_the_section() {
        // A click before the bundle loaded: the write answers Datastar's request only, so the
        // plain post is sent back to the page's `GET` with nothing applied.
        let (state, _) = test_state("section-plain-post").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        for (uri, form) in [
            (OVERVIEW.to_string(), "name=Plain+Title&intent=save"),
            (OVERVIEW.to_string(), "intent=submit"),
            (
                format!("{DATASET}/fields/keywords/add"),
                "keywords.row=r0&keywords.r0.text=word",
            ),
            (format!("{DATASET}/fields/keywords/r0/remove"), "keywords.row=r0"),
        ] {
            let response = as_session(&app, post(&uri, form), &session).await;
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
            let page = uri.find("/fields/").map_or(uri.as_str(), |at| &uri[..at]);
            assert_eq!(location(&response).as_deref(), Some(page), "{uri}");
        }
        let stored = DraftRepository::find(&*state.editor, "0801d").await.expect("read");
        assert!(stored.is_none(), "nothing was stored: {stored:?}");
        let submitted = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .expect("read");
        assert!(submitted.is_none(), "nothing was submitted: {submitted:?}");
    }

    #[tokio::test]
    async fn a_depositor_opens_the_form_for_a_project_assigned_to_them() {
        let (state, _) = test_state("section-open").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, get(OVERVIEW), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.starts_with("<!DOCTYPE html>"), "{body}");
        // The form opens pre-filled from the published metadata, with
        // nothing saved over it yet.
        assert!(body.contains("Basler Edition der Bernoulli-Briefwechsel"), "{body}");
        assert!(body.contains(&format!(r#"action="{OVERVIEW}""#)), "{body}");
    }

    #[tokio::test]
    async fn a_section_this_reader_does_not_see_is_a_404_rather_than_a_403() {
        // The reader invented the segment, so there is no assigned-project question a
        // 403 would be answering — and `legal` is absent from a depositor's rail
        // entirely, so nothing linked them there.
        let (state, _) = test_state("section-audience").await;
        let depositor = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let rdu = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let app = test_app(&state);

        let session = a_session(&state, depositor.id).await;
        let refused = as_session(&app, get("/editor/projects/0801d/sections/legal"), &session).await;
        assert_eq!(refused.status(), StatusCode::NOT_FOUND);

        let session = a_session(&state, rdu.id).await;
        let allowed = as_session(&app, get("/editor/projects/0801d/sections/legal"), &session).await;
        assert_eq!(allowed.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_section_that_does_not_exist_is_a_404() {
        let (state, _) = test_state("section-unknown").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        for uri in [
            "/editor/projects/0801d/sections/nope",
            "/editor/projects/0801d/sections/OVERVIEW",
            "/editor/projects/not%20a%20code/sections/overview",
        ] {
            let response = as_session(&app, get(uri), &session).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[tokio::test]
    async fn a_project_that_is_not_assigned_is_a_403_on_the_form_too() {
        // The access check runs before anything is read: a 404 for an unpublished
        // shortcode beside a 403 for a published one would make the pair an
        // oracle for which projects exist.
        let (state, _) = test_state("section-forbidden").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let read = as_session(&app, get("/editor/projects/0803/sections/overview"), &session).await;
        assert_eq!(read.status(), StatusCode::FORBIDDEN);
        let write = as_session(&app, enhanced("/editor/projects/0803/sections/overview", "name=Mine"), &session).await;
        assert_eq!(write.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_signed_out_visitor_is_sent_to_login_and_back_to_the_section() {
        let (state, _) = test_state("section-anonymous").await;
        let app = test_app(&state);

        let response = app.clone().oneshot(get(OVERVIEW)).await.expect("completes");
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response).as_deref(), Some(&format!("/login?next={OVERVIEW}")[..]));
    }

    #[tokio::test]
    async fn a_save_stores_the_draft_and_answers_the_region_with_the_saved_notice() {
        // A save must always be possible. Its answer is the region, never a document: Datastar
        // patches it in by id.
        let (state, _) = test_state("section-save").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let saved = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title"), &session).await;
        assert_eq!(saved.status(), StatusCode::OK);
        assert_eq!(location(&saved), None);
        let region = body_string(saved).await;
        assert!(!region.contains("<html"), "{region}");
        assert!(region.contains(&format!(r#"id="{}""#, page::REGION_ID)), "{region}");
        assert!(region.contains("A New Title"), "{region}");
        assert!(region.contains("Draft last saved"), "{region}");
        let live = region.find(r#"aria-live="polite""#).expect("the live region");
        assert!(region[live..].contains("Draft saved."), "{region}");

        let stored = DraftRepository::find(&*state.editor, "0801d")
            .await
            .expect("read")
            .expect("row");
        assert!(stored.payload.contains("A New Title"), "{}", stored.payload);

        // The notice belongs to the answer, not to the page: a reload says nothing about a save.
        let reloaded = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(reloaded.contains("A New Title"), "{reloaded}");
        assert!(!reloaded.contains("Draft saved."), "{reloaded}");
    }

    #[tokio::test]
    async fn a_first_enhanced_save_of_an_online_project_shows_it_as_a_draft_in_the_rail() {
        // Online until the first stored draft; the enhanced region must show the state after it.
        let (_, app, session) = a_depositor_on("section-state-after-save").await;
        let card = |state: ProjectState| state_badge(state).into_string();

        let before = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(before.contains(&card(ProjectState::Online)), "{before}");

        let region = body_string(as_session(&app, enhanced(OVERVIEW, "name=A%20name"), &session).await).await;
        assert!(region.contains(&card(ProjectState::Draft)), "{region}");
        assert!(!region.contains(&card(ProjectState::Online)), "{region}");
    }

    #[tokio::test]
    async fn the_enhanced_path_answers_with_the_region_rather_than_a_document() {
        // Datastar treats a `text/html` response as a `datastar-patch-elements`
        // and matches by `id` in `outer` mode, so a whole document would try to
        // patch `<html>`.
        let (state, _) = test_state("section-datastar").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "name=Enhanced+Title"), &session).await;
        // 200, not a redirect and not a 4xx: Datastar processes a body only on a
        // 200, so any other status loses what the response was carrying.
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(!body.contains("<!DOCTYPE"), "{body}");
        assert!(body.starts_with(&format!(r#"<section id="{}""#, page::REGION_ID)), "{body}");
        assert!(body.contains("Draft saved."), "{body}");
        assert!(body.contains("Enhanced Title"), "{body}");
        // The rail comes back with it, or a save that answers the last required
        // field leaves the rail still saying something is missing.
        assert!(body.contains(r#"aria-label="Form sections""#), "{body}");
    }

    #[tokio::test]
    async fn one_project_has_one_draft_however_its_shortcode_is_capitalised() {
        // `drafts.shortcode` is exact-match while the published lookup and the
        // assigned-project check both fold ASCII case, so keying on the path segment
        // as typed would give `/080c` and `/080C` a row each — and two people
        // editing one project would each keep half the edits with nothing to say
        // so.
        let db = open_test_db("section-case").await;
        let state = state_over(db.editor.clone());
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["080C"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/projects/080C/sections/overview", "name=Upper"),
            &session,
        )
        .await;
        as_session(
            &app,
            enhanced("/editor/projects/080c/sections/overview", "name=Lower"),
            &session,
        )
        .await;

        assert_eq!(db.editor.count_rows("drafts").await, 1);
        let row = DraftRepository::find(&*state.editor, "080c").await.expect("read").expect("row");
        assert_eq!(row.shortcode, "080c");
        // Last write wins, which is the documented concurrency model — the point
        // is that both writes reached the same row.
        assert!(row.payload.contains("Lower"), "{}", row.payload);
    }

    #[tokio::test]
    async fn a_save_touches_only_the_fields_the_posted_section_owns() {
        // A section posts its own fields, and an applier reads an absent name as
        // "this section did not carry that field" — so saving Overview must
        // leave the Dataset section's fields exactly as they were, even though
        // the body could name them.
        let (state, _) = test_state("section-scope").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // `provenance` lives in the Dataset section and is a field the form
        // reads, so it is the strongest case: a name the decoder knows, posted
        // to a section that does not own it.
        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&provenance=Injected"), &session).await;

        let row = DraftRepository::find(&*state.editor, "0801d")
            .await
            .expect("read")
            .expect("row");
        let draft: ProjectDraft = serde_json::from_str(&row.payload).expect("parses");
        assert_eq!(draft.get("name").and_then(|v| v.as_str()), Some("A New Title"));
        assert!(draft.get("provenance").is_none(), "{}", row.payload);
    }

    #[tokio::test]
    async fn a_depositor_cannot_write_an_rdu_only_field_by_posting_it() {
        // The audience check has one home — the registry, which the decoder
        // consults too — so this is closed by the same call that decides what
        // the form renders, not by a second check here.
        let (state, _) = test_state("section-audience-write").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let before = state.published.get("0801d").expect("0801d").url.clone();
        as_session(&app, enhanced(OVERVIEW, "name=Fine&url=https%3A%2F%2Fevil.example"), &session).await;

        let row = DraftRepository::find(&*state.editor, "0801d")
            .await
            .expect("read")
            .expect("row");
        let draft: ProjectDraft = serde_json::from_str(&row.payload).expect("parses");
        assert_eq!(draft.get("name").and_then(|v| v.as_str()), Some("Fine"));
        // Unchanged, and specifically still the published value rather than the
        // posted one — `url` is RDU-only and has no declared shape either way.
        assert_eq!(draft.get("url"), before.as_ref());
    }

    /// Record a finished review round on `0801d`, as the transition that ended
    /// it would have.
    async fn a_round(state: &EditorState, actor: Uuid, outcome: ReviewOutcome, note: &str) {
        a_round_with(state, actor, outcome, Some(note), None).await;
    }

    /// The same, with the note and the decision snapshot chosen.
    async fn a_round_with(
        state: &EditorState,
        actor: Uuid,
        outcome: ReviewOutcome,
        note: Option<&str>,
        review_state: Option<&str>,
    ) {
        let submission = Submission {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            payload: "{}".to_string(),
            state: SubmissionState::InReview,
            submitted_by: Some(actor),
            submitted_at: Utc::now(),
            reviewed_by: Some(actor),
            reviewed_at: Some(Utc::now()),
            reviewer_note: None,
            review_state: review_state.map(str::to_string),
        };
        SubmissionRepository::create(&*state.editor, &submission).await.unwrap();
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: submission.shortcode.clone(),
            submission_id: submission.id,
            outcome,
            note: note.map(str::to_string),
            review_state: submission.review_state.clone(),
            submitted_payload: Some(submission.payload.clone()),
            actor: Some(actor),
            at: Utc::now(),
        };
        let applied = ReviewRoundRepository::discard(&*state.editor, submission.id, &round)
            .await
            .unwrap();
        assert_eq!(applied, Transition::Applied, "the fixture's round should be recorded");
    }

    /// A box is an alert with a title. Matched by title, not text: a flash's body
    /// can quote a heading ("Submitted for review. The form is read-only...").
    fn has_box(body: &str, title: &str) -> bool {
        body.contains(&format!(r#"<p class="alert-title">{title}</p>"#))
    }

    async fn a_record_waiting_for_a_release(state: &EditorState, approved_by: Uuid) {
        let published = state.published.get("0801d").expect("a published fixture");
        let mut approved = ProjectDraft::from_raw(published);
        approved.set("name", serde_json::json!("What RDU Approved"));
        ApprovedRecordRepository::create(
            &*state.editor,
            &editor_core::records::ApprovedRecord {
                id: uuid::Uuid::new_v4(),
                shortcode: "0801d".to_string(),
                payload: serde_json::to_string(&approved).expect("serializes"),
                approved_by: Some(approved_by),
                approved_at: chrono::Utc::now(),
            },
        )
        .await
        .expect("create");
    }

    #[tokio::test]
    async fn a_returned_project_shows_the_depositor_what_rdu_asked_for() {
        // The reviewer note has no other home. The form is where the depositor
        // acts on it, so it is where it is shown — and it rides inside the
        // region, so a save does not clear it.
        let (state, _) = test_state("section-note").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round(
            &state,
            user.id,
            ReviewOutcome::ChangesRequested,
            "Please add a German description.",
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(body.contains("RDU asked for changes"), "{body}");
        assert!(body.contains("Please add a German description."), "{body}");

        let rdu = a_user(&state, "rdu@example.test", "An RDU Member", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        let seen_by_rdu = body_string(as_session(&app, get(OVERVIEW), &rdu_session).await).await;
        assert!(seen_by_rdu.contains("A reviewer asked for changes"), "{seen_by_rdu}");
        assert!(!seen_by_rdu.contains("Your draft"), "{seen_by_rdu}");
        assert!(!seen_by_rdu.contains("until you submit"), "{seen_by_rdu}");
    }

    #[tokio::test]
    async fn saving_a_draft_does_not_clear_the_reviewer_note() {
        // The note describes the round the depositor is answering, so it has to
        // survive them saving their answer to it — otherwise it disappears the
        // moment they start acting on it. It now lives on an append-only table
        // no save writes to, which is what makes that structural rather than a
        // rule the upsert has to remember; the assertion is on the *rendered*
        // form, since that is where the guarantee is observable.
        let (state, _) = test_state("section-note-save").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round(
            &state,
            user.id,
            ReviewOutcome::ChangesRequested,
            "Please add a German description.",
        )
        .await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "name=A%20name"), &session).await;

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(body.contains("Please add a German description."), "{body}");
        let stored = DraftRepository::find(&*state.editor, "0801d").await.unwrap().unwrap();
        assert!(stored.payload.contains("A name"), "the save landed: {}", stored.payload);

        // The autosave's region carries the Saved notice, which is not a flash
        // that owns the page: the standing note stays beside it.
        let region = body_string(as_session(&app, enhanced(OVERVIEW, "name=Another%20name"), &session).await).await;
        assert!(region.contains("Draft saved."), "{region}");
        assert!(has_box(&region, "RDU asked for changes"), "{region}");
        assert!(region.contains("Please add a German description."), "{region}");
    }

    #[tokio::test]
    async fn only_a_round_that_asks_something_of_the_depositor_gets_a_box() {
        // A banner reading "RDU asked for changes" for a rejection would tell the
        // depositor to answer a closed round. A withdrawal was the depositor's own
        // act, and an approval shows only while its release is awaited
        // (`an_approved_round_shows_one_box_while_its_release_is_awaited`).
        let outcomes = [
            (ReviewOutcome::ChangesRequested, "RDU asked for changes", true),
            (ReviewOutcome::Rejected, "RDU rejected this submission", true),
            (ReviewOutcome::Approved, "RDU approved this project", false),
            (ReviewOutcome::Withdrawn, "The submission was taken back", false),
        ];
        for (outcome, heading, shown) in outcomes {
            let (state, _) = test_state(&format!("section-wording-{outcome}")).await;
            let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
            let session = a_session(&state, user.id).await;
            a_round(&state, user.id, outcome, "The note.").await;
            let app = test_app(&state);

            let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
            assert_eq!(has_box(&body, heading), shown, "{outcome}: {body}");
            for (_, other, _) in outcomes {
                if other != heading {
                    assert!(!has_box(&body, other), "{outcome} also rendered {other:?}");
                }
            }
        }
    }

    #[tokio::test]
    async fn an_approved_round_shows_one_box_while_its_release_is_awaited() {
        let (state, _) = test_state("section-approved-box").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round(&state, user.id, ReviewOutcome::Approved, "Looks good.").await;
        a_record_waiting_for_a_release(&state, user.id).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert_eq!(body.matches("RDU approved this project").count(), 1, "{body}");
        assert!(body.contains("same working day"), "{body}");
        assert!(body.contains("Looks good."), "the round's note rides in the same box: {body}");
        assert!(!body.contains("Waiting for the next release"), "{body}");

        let region = body_string(as_session(&app, enhanced(OVERVIEW, "name=A%20name"), &session).await).await;
        assert_eq!(region.matches("RDU approved this project").count(), 1, "{region}");
        assert!(region.contains("Draft saved."), "{region}");

        // A later round that is not an approval leaves the wait: the box stays,
        // without that round's details.
        a_round(&state, user.id, ReviewOutcome::Withdrawn, "Taken back.").await;
        let later = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert_eq!(later.matches("RDU approved this project").count(), 1, "{later}");
        assert!(!later.contains("Looks good."), "{later}");
        assert!(!has_box(&later, "The submission was taken back"), "{later}");
    }

    #[tokio::test]
    async fn a_rejected_submission_is_visible_to_the_depositor_with_its_reason() {
        // The gap this closes: a rejection discards the submission, notifications
        // are out of scope, and the lifecycle states have no Rejected — so without
        // this the depositor's work vanishes with no signal whatever, and
        // repeated reject cycles leave no trace anywhere.
        let (state, _) = test_state("section-rejected").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round(&state, user.id, ReviewOutcome::Rejected, "Out of scope for this repository.").await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;

        assert!(body.contains("RDU rejected this submission"), "{body}");
        assert!(body.contains("Out of scope for this repository."), "{body}");
        // And the other half they need: their work is not gone.
        assert!(body.contains("Your draft is still here"), "{body}");
        assert!(body.contains("Submit for review"), "the form is editable again: {body}");
    }

    #[tokio::test]
    async fn an_approval_shows_the_depositor_the_value_rdu_put_in_place_of_theirs() {
        // A reviewer may edit before accepting and there is no second approver, which waives the
        // second approver, so a substituted value is seen by nobody unless the
        // depositor is shown it here.
        let (state, _) = test_state("section-substitution").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round_with(
            &state,
            user.id,
            ReviewOutcome::Approved,
            None,
            Some(r#"{"name":{"decision":"accept","value":"The title RDU wrote"}}"#),
        )
        .await;
        a_record_waiting_for_a_release(&state, user.id).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;

        assert!(body.contains("Values RDU changed before deciding"), "{body}");
        assert!(body.contains("The title RDU wrote"), "{body}");
        // Named by its label, not its member name: the depositor knows the
        // field by what the form calls it.
        assert!(body.contains(r#"<strong id="round-name-label">Name</strong>"#), "{body}");
    }

    #[tokio::test]
    async fn a_field_accepted_as_submitted_is_not_listed_as_changed_by_rdu() {
        // Accepting the depositor's own value is not a substitution, and
        // listing it would tell them RDU had rewritten something it had not.
        let (state, _) = test_state("section-no-substitution").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round_with(
            &state,
            user.id,
            ReviewOutcome::Approved,
            None,
            Some(r#"{"name":{"decision":"accept"}}"#),
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!body.contains("Values RDU changed before deciding"), "{body}");
    }

    #[tokio::test]
    async fn a_returned_draft_is_distinguishable_from_one_never_submitted() {
        // The state list is fixed at five and has no "returned", so the
        // difference has to be the round rather than a sixth state.
        let (state, _) = test_state("section-returned-vs-fresh").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // Never submitted: a plain editable form and nothing about a review.
        let fresh = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!fresh.contains("RDU asked for changes"), "{fresh}");

        a_round(
            &state,
            user.id,
            ReviewOutcome::ChangesRequested,
            "Please add a German description.",
        )
        .await;

        let returned = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(returned.contains("RDU asked for changes"), "{returned}");
        assert!(returned.contains("This project is a draft again"), "{returned}");
    }

    /// A saved draft that differs from the published project, so a submit has
    /// something to send. `name` is the field the overview form owns and every
    /// committed project has, which keeps the change one field wide.
    async fn a_changed_draft(state: &EditorState, app: &axum::Router, session: &str) {
        let saved = as_session(app, enhanced(OVERVIEW, "name=A+New+Title"), session).await;
        assert_eq!(saved.status(), StatusCode::OK, "the fixture's save should be accepted");
        let stored = DraftRepository::find(&*state.editor, "0801d").await.unwrap();
        assert!(stored.is_some(), "the fixture should leave a draft");
    }

    #[tokio::test]
    async fn submitting_a_draft_creates_the_pending_submission() {
        // The submission carries the draft as it stands, and the answer says it was sent.
        let (state, _) = test_state("section-submit").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let region = body_string(response).await;
        assert!(region.contains("Sent to RDU"), "{region}");

        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        assert_eq!(submission.state, SubmissionState::Submitted);
        assert_eq!(submission.submitted_by, Some(user.id));
        assert!(submission.payload.contains("A New Title"), "{}", submission.payload);
        assert_eq!(submission.review_state, None);
        assert_eq!(submission.reviewed_by, None);
    }

    #[tokio::test]
    async fn after_submitting_the_page_shows_the_flash_and_a_later_visit_the_locked_box() {
        let (state, _) = test_state("section-submit-one-box").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        let region =
            body_string(as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await).await;
        assert!(has_box(&region, "Sent to RDU"), "{region}");
        assert!(!has_box(&region, "Submitted for review"), "{region}");

        let later = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(has_box(&later, "Submitted for review"), "{later}");
        assert!(!has_box(&later, "Sent to RDU"), "{later}");
    }

    #[tokio::test]
    async fn an_rdu_member_and_a_depositor_read_different_words_on_a_submitted_project() {
        let (state, _) = test_state("section-submitted-audiences").await;
        let depositor = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let depositor_session = a_session(&state, depositor.id).await;
        let rdu = a_user(&state, "rdu@example.test", "An RDU Member", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &depositor_session).await;
        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &depositor_session).await;

        let seen_by_rdu = body_string(as_session(&app, get(OVERVIEW), &rdu_session).await).await;
        assert!(seen_by_rdu.contains("waiting in the review queue"), "{seen_by_rdu}");
        assert!(seen_by_rdu.contains(r#"href="/editor/review""#), "{seen_by_rdu}");
        assert!(!seen_by_rdu.contains("Ask RDU"), "{seen_by_rdu}");

        let seen_by_depositor = body_string(as_session(&app, get(OVERVIEW), &depositor_session).await).await;
        assert!(seen_by_depositor.contains("until RDU has looked at it"), "{seen_by_depositor}");
        assert!(!seen_by_depositor.contains("review queue"), "{seen_by_depositor}");
    }

    #[tokio::test]
    async fn an_rdu_member_reads_the_approved_wording_without_the_depositors_next_step() {
        let (state, _) = test_state("section-approved-rdu").await;
        let depositor = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let rdu = a_user(&state, "rdu@example.test", "An RDU Member", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        a_round(&state, depositor.id, ReviewOutcome::Approved, "Looks good.").await;
        a_record_waiting_for_a_release(&state, depositor.id).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &rdu_session).await).await;
        assert!(body.contains("Approved and waiting for a release"), "{body}");
        assert!(!body.contains("your next changes go to RDU"), "{body}");
        assert!(!body.contains("Ask RDU"), "{body}");
    }

    #[tokio::test]
    async fn submitting_records_no_review_round() {
        // A round is written by what *ends* one. A submission that recorded one
        // would put an outcome on the depositor's form describing a review
        // nobody has done.
        let (state, _) = test_state("section-submit-no-round").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn submitting_leaves_the_draft_in_place() {
        // What makes request-changes and withdraw work: the
        // depositor comes back to the draft, so submit must not consume it.
        let (state, _) = test_state("section-submit-keeps-draft").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the draft survives the submission");
        assert!(draft.payload.contains("A New Title"), "{}", draft.payload);
    }

    #[tokio::test]
    async fn submitting_with_a_required_field_emptied_is_refused_and_names_it() {
        // `shortDescription` is emptied through the form rather than written straight to the draft,
        // because that is the only way a depositor reaches this state: the control renders,
        // they clear it, and the value is a valid `ProjectRaw` member the whole way — which
        // is why `to_raw` cannot catch it.
        let (state, _) = test_state("section-submit-unanswered").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced(OVERVIEW, "name=A+New+Title&shortDescription=&intent=submit"),
            &session,
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "a refusal re-renders rather than redirecting"
        );
        let body = body_string(response).await;
        assert!(body.contains(UNANSWERED_MESSAGE), "the field-level error shows: {body}");
        assert!(
            body.contains("some required fields have no value"),
            "the refusal promises named fields: {body}"
        );
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
        // A refusal costs the submission, never the editing.
        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the draft survives a refused submission");
        assert!(draft.payload.contains("A New Title"), "{}", draft.payload);
    }

    #[tokio::test]
    async fn a_required_field_in_another_section_is_refused_with_a_link_to_it() {
        // The gate is whole-project while the form is sectioned, so the field at
        // fault is routinely not on the page the depositor submitted from.
        // Without the link the refusal names a field the reader cannot find
        // among six sections.
        let (state, _) = test_state("section-submit-unanswered-elsewhere").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // Emptied **through the route a depositor uses**, because hand-building `keywords: []` is a
        // state the real path does not produce: removing the last row drops the member
        // entirely, `keywords` being a non-`Option` `Vec` whose applier uses absent as its
        // empty state. Only the real path reaches what the gate must catch.
        as_session(
            &app,
            enhanced(
                "/editor/projects/0801d/sections/dataset/fields/keywords/r0/remove",
                "keywords.row=r0&keywords.r0.lang=en&keywords.r0.text=the+only+keyword",
            ),
            &session,
        )
        .await;
        let stored = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(
            !stored.payload.contains("\"keywords\""),
            "the member is absent: {}",
            stored.payload
        );

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;
        let body = body_string(response).await;
        assert!(
            body.contains("some required fields have no value"),
            "the named refusal, not the generic contract one: {body}"
        );
        assert!(
            body.contains("/editor/projects/0801d/sections/dataset"),
            "the section holding the field is linked: {body}"
        );
        assert!(body.contains("Keywords"), "the field is named: {body}");
    }

    #[tokio::test]
    async fn submitting_a_published_project_unchanged_is_not_refused_by_the_obligation_gate() {
        // The corpus-wide guarantee at the route rather than in the unit test:
        // bounding the required tier by what the published corpus answers is
        // what keeps the gate from refusing a live project. If it did refuse
        // one, the refusal here would be the obligation gate and not the
        // "nothing to submit" one that a genuinely unchanged draft earns.
        let (state, _) = test_state("section-submit-unanswered-published").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;
        let body = body_string(response).await;
        assert!(
            !body.contains(UNANSWERED_MESSAGE),
            "a published project answers every required field: {body}"
        );
        assert!(
            body.contains("identical to what is published"),
            "the refusal it does earn is the unchanged one: {body}"
        );
    }

    #[tokio::test]
    async fn a_draft_differing_only_in_git_owned_members_has_nothing_to_submit() {
        // A released created project's kept draft: its licence and citation predate RDU's in git.
        let (state, _) = test_state("section-submit-git-owned-only").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        let mut draft = ProjectDraft::from_raw(state.published.get("0801d").expect("a published project"));
        draft.set("legalInfo", json!([]));
        draft.set("howToCite", json!("A seeded citation."));
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord {
                shortcode: "0801d".to_string(),
                payload: serde_json::to_string(&draft).unwrap(),
                updated_by: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
        )
        .await
        .unwrap();

        let body = body_string(as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await).await;
        assert!(body.contains("identical to what is published"), "{body}");
    }

    const DATASET: &str = "/editor/projects/0801d/sections/dataset";

    /// A depositor with the dataset section open.
    /// The stored draft for `shortcode`, as the repository holds it.
    async fn stored_draft(state: &EditorState, shortcode: &str) -> ProjectDraft {
        let row = DraftRepository::find(&*state.editor, shortcode)
            .await
            .expect("read")
            .expect("a stored draft");
        serde_json::from_str(&row.payload).expect("parses")
    }

    async fn a_depositor_on(name: &str) -> (TestState, axum::Router, String) {
        let (state, _) = test_state(name).await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        (state, app, session)
    }

    #[tokio::test]
    async fn adding_a_row_renders_one_more_and_stores_nothing_extra() {
        // The blank row is a rendering, not a stored value:
        // `apply_multilingual_rows` drops a row with no text in any language,
        // and it must, or a published file fills with empty objects. It survives
        // the next round trip because the tile emits a hidden `{field}.row` for
        // it and the body carries the key back.
        let (state, app, session) = a_depositor_on("section-add-row").await;

        let response = as_session(
            &app,
            enhanced(
                &format!("{DATASET}/fields/keywords/add"),
                "keywords.row=r0&keywords.r0.lang=en&keywords.r0.text=manuscripts",
            ),
            &session,
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "a row action re-renders rather than redirecting"
        );
        let body = body_string(response).await;

        // The row that was filled in comes back, and one blank row is added
        // under a fresh key.
        assert!(body.contains("manuscripts"), "the filled row survives: {body}");
        assert!(body.contains(r#"name="keywords.r1.text""#), "the new row renders: {body}");

        // Only the filled row reached storage. The blank one is a rendering.
        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        let stored: serde_json::Value = serde_json::from_str(&draft.payload).unwrap();
        assert_eq!(
            stored.get("keywords"),
            Some(&serde_json::json!([{ "en": "manuscripts" }])),
            "{}",
            draft.payload
        );
    }

    /// A Disciplines row switched to "From the UNESCO nomenclature" before its link is typed, as
    /// the autosave posts it: no intent.
    const UNESCO_ENTRY_WITHOUT_LINK: &str = "disciplines.row=r0&disciplines.r0.kind=reference\
                                                 &disciplines.r0.ref.type=Skos&disciplines.r0.ref.url=\
                                                 &disciplines.r0.ref.label=&disciplines.r0.text.en=";

    #[tokio::test]
    async fn an_autosave_keeps_a_row_that_is_still_being_filled_in() {
        let (state, app, session) = a_depositor_on("section-autosave-row").await;

        let response = as_session(&app, enhanced(DATASET, UNESCO_ENTRY_WITHOUT_LINK), &session).await;
        let body = body_string(response).await;

        assert!(
            body.contains(r#"name="disciplines.r0.kind" value="reference" checked"#),
            "the row stays, on the branch just chosen: {body}"
        );
        assert_eq!(stored_draft(&state, "0801d").await.get("disciplines"), None);
    }

    /// A stored keyword, then a line typed in a new row whose language the depositor has not
    /// reached yet.
    const KEYWORD_WITHOUT_LANGUAGE: &str = "keywords.row=r0&keywords.r0.lang=en&keywords.r0.text=manuscripts\
                                            &keywords.row=r1&keywords.r1.lang=&keywords.r1.text=Handschriften";
    const LANGUAGE_ERROR: &str = "Choose a language for this line.";

    #[tokio::test]
    async fn an_autosave_keeps_a_typed_line_that_has_no_language_yet_and_stores_nothing_for_it() {
        let (state, app, session) = a_depositor_on("section-autosave-no-language").await;

        let body = body_string(as_session(&app, enhanced(DATASET, KEYWORD_WITHOUT_LANGUAGE), &session).await).await;

        assert!(body.contains(r#"value="Handschriften""#), "the line stays on screen: {body}");
        assert!(body.contains(r#"<option value="" selected>Choose language</option>"#), "{body}");
        assert!(
            !body.contains(LANGUAGE_ERROR),
            "the depositor is still on the way to the select: {body}"
        );
        assert_eq!(
            stored_draft(&state, "0801d").await.get("keywords"),
            Some(&json!([{ "en": "manuscripts" }])),
            "only the line with a language is stored"
        );
    }

    #[tokio::test]
    async fn an_explicit_save_stores_the_rest_and_keeps_the_line_with_an_error_on_its_language() {
        let (state, app, session) = a_depositor_on("section-save-no-language").await;

        let response = as_session(
            &app,
            enhanced(DATASET, &format!("{KEYWORD_WITHOUT_LANGUAGE}&intent=save")),
            &session,
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "re-rendered, not redirected: the line is not stored"
        );
        let body = body_string(response).await;

        assert!(body.contains(r#"value="Handschriften""#), "the line stays on screen: {body}");
        assert_eq!(body.matches(LANGUAGE_ERROR).count(), 1, "{body}");
        assert!(body.contains("it was not saved and is marked below"), "{body}");
        let select = body.find(r#"id="keywords-r1-0-lang""#).expect("the flagged select");
        let select_end = body[select..].find('>').expect("the tag ends") + select;
        assert!(body[select..select_end].contains("aria-invalid"), "{body}");
        assert!(body[select..select_end].contains("autofocus"), "focus goes to it: {body}");
        assert_eq!(
            stored_draft(&state, "0801d").await.get("keywords"),
            Some(&json!([{ "en": "manuscripts" }])),
            "everything storable was stored"
        );
    }

    /// Clicking Save blurs the text box, so the form's debounced autosave fires a second after the
    /// save's answer and re-renders the form from what the page then posts.
    #[tokio::test]
    async fn the_autosave_after_a_save_keeps_the_error_on_a_line_still_without_a_language() {
        let (_state, app, session) = a_depositor_on("section-save-then-autosave-no-language").await;
        let marker = r#"name="keywords.r1.lang-missing" value="0""#;

        let save = enhanced(DATASET, &format!("{KEYWORD_WITHOUT_LANGUAGE}&intent=save"));
        let saved = body_string(as_session(&app, save, &session).await).await;
        assert_eq!(saved.matches(LANGUAGE_ERROR).count(), 1, "{saved}");
        assert!(saved.contains(marker), "{saved}");

        let autosave = enhanced(DATASET, &format!("{KEYWORD_WITHOUT_LANGUAGE}&keywords.r1.lang-missing=0"));
        let autosaved = body_string(as_session(&app, autosave, &session).await).await;
        assert_eq!(autosaved.matches(LANGUAGE_ERROR).count(), 1, "{autosaved}");
        assert!(autosaved.contains(marker), "flagged again on the autosave after: {autosaved}");
        assert!(autosaved.contains("it was not saved and is marked below"), "{autosaved}");
        let select = autosaved.find(r#"id="keywords-r1-0-lang""#).expect("the flagged select");
        let select_end = autosaved[select..].find('>').expect("the tag ends") + select;
        assert!(
            !autosaved[select..select_end].contains("autofocus"),
            "an autosave moves no focus: {autosaved}"
        );

        let chosen = KEYWORD_WITHOUT_LANGUAGE.replace("keywords.r1.lang=&", "keywords.r1.lang=de&");
        let autosave = enhanced(DATASET, &format!("{chosen}&keywords.r1.lang-missing=0"));
        let fixed = body_string(as_session(&app, autosave, &session).await).await;
        assert!(!fixed.contains(LANGUAGE_ERROR), "a language was chosen: {fixed}");
        assert!(!fixed.contains("lang-missing"), "{fixed}");
    }

    #[tokio::test]
    async fn submit_refuses_a_line_with_no_language_after_storing_the_draft_and_creates_nothing() {
        let (state, app, session) = a_depositor_on("section-submit-no-language").await;

        let response = as_session(
            &app,
            enhanced(DATASET, &format!("{KEYWORD_WITHOUT_LANGUAGE}&intent=submit")),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "a refusal re-renders");
        let body = body_string(response).await;

        assert!(body.contains(SUBMIT_REFUSED_LANGUAGE), "{body}");
        assert_eq!(body.matches(LANGUAGE_ERROR).count(), 1, "{body}");
        assert!(body.contains(r#"value="Handschriften""#), "the line stays on screen: {body}");
        assert_eq!(
            stored_draft(&state, "0801d").await.get("keywords"),
            Some(&json!([{ "en": "manuscripts" }])),
            "the draft write happens first"
        );
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
    }

    #[tokio::test]
    async fn disciplines_from_the_snsf_list_and_the_unesco_nomenclature_are_stored_and_survive_a_resave() {
        let (state, app, session) = a_depositor_on("section-disciplines-snsf").await;
        let picks = format!(
            "disciplines.row=r0&disciplines.r0.kind=snsf&disciplines.r0.snsf=10404\
             &disciplines.row=r1&disciplines.r1.kind=reference&disciplines.r1.ref.type=Skos\
             &disciplines.r1.ref.url={}&disciplines.r1.ref.label=Fine+arts",
            urlencoding("http://skos.um.es/unesco6/5506")
        );

        let response = as_session(&app, enhanced(DATASET, &picks), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let expected = json!([
            { "en": "10404 Visual arts and Art history" },
            { "type": "Skos", "url": "http://skos.um.es/unesco6/5506", "text": "Fine arts" }
        ]);
        let stored = stored_draft(&state, "0801d").await;
        assert_eq!(stored.get("disciplines"), Some(&expected));

        let dataset = registry::sections_for(Audience::RduOnly)
            .into_iter()
            .find(|section| section.id == "dataset")
            .expect("the dataset section");
        let response = as_session(&app, enhanced(DATASET, &untouched_body(&stored, dataset)), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(stored_draft(&state, "0801d").await.get("disciplines"), Some(&expected));

        let response = as_session(&app, enhanced(DATASET, &format!("{picks}&intent=submit")), &session).await;
        let region = body_string(response).await;
        assert!(region.contains("Sent to RDU"), "{region}");
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        let submitted: ProjectDraft = serde_json::from_str(&submission.payload).expect("the payload is a draft");
        assert_eq!(submitted.get("disciplines"), Some(&expected));
        let written = write_draft(&submitted).expect("the submission writes");
        let project: ProjectRaw = serde_json::from_str(&written).expect("the written draft is a project");
        assert_eq!(project.disciplines.len(), 2);
        assert!(matches!(project.disciplines[0], shared_metadata::project::Discipline::Text(_)));
        assert!(matches!(
            project.disciplines[1],
            shared_metadata::project::Discipline::Reference(_)
        ));
    }

    #[test]
    fn a_proposal_finding_names_the_field_by_its_label_and_counts_rows_from_one() {
        let finding = |field, index| {
            ProposalFault::Finding(editor_core::proposals::EntityFinding {
                field,
                index,
                message: "the link is not a full web address".to_string(),
            })
        };
        assert_eq!(
            proposal_fault_message(ProposalKind::Person, finding("sameAs", Some(1))),
            "Authority records, entry 2: the link is not a full web address"
        );
        assert_eq!(
            proposal_fault_message(ProposalKind::Organization, finding("url", None)),
            "URL: the link is not a full web address"
        );
        let address = serde_json::json!({
            "name": "N",
            "url": "https://www.example.org",
            "address": { "street": "S", "locality": "L", "country": "C" },
        });
        let [only] = editor_core::proposals::check_organization(&address, None)
            .try_into()
            .expect("one finding");
        assert_eq!(
            proposal_fault_message(ProposalKind::Organization, ProposalFault::Finding(only)),
            "Address: needs a postal code once any part of it is given"
        );
    }

    /// An Additional material row holding a value without its format.
    const UNFORMATTED_LINK: &str = "additionalMaterial.row=r0&additionalMaterial.r0=www.dasch.swiss";

    /// Whether `body` marks the control posting as `control` invalid.
    fn marks(body: &str, control: &str) -> bool {
        body.split("<input")
            .find(|input| input.contains(&format!(r#"name="{control}""#)))
            .is_some_and(|input| input.contains(r#"aria-invalid="true""#))
    }

    #[tokio::test]
    async fn save_add_submit_and_the_reloaded_page_show_the_same_format_error() {
        let (state, app, session) = a_depositor_on("section-format-parity").await;
        let message = crate::form::widgets::format_message(editor_core::form::format::ValueKind::Link);
        let add = format!("{DATASET}/fields/additionalMaterial/add");
        let save = format!("{UNFORMATTED_LINK}&{INTENT}={}", page::SAVE);
        let submit = format!("{UNFORMATTED_LINK}&{INTENT}={}", page::SUBMIT);

        let mut renders = Vec::new();
        for (path, request) in [
            ("save", enhanced(DATASET, &save)),
            ("reload", get(DATASET)),
            ("add", enhanced(&add, UNFORMATTED_LINK)),
            ("submit", enhanced(DATASET, &submit)),
        ] {
            renders.push((path, body_string(as_session(&app, request, &session).await).await));
        }

        for (path, body) in &renders {
            assert!(marks(body, "additionalMaterial.r0"), "{path}: {body}");
            assert!(body.contains(message), "{path}: {body}");
        }
        for (path, body) in renders.iter().filter(|(path, _)| path.ends_with("submit")) {
            assert!(body.contains(SUBMIT_REFUSED_FORMAT), "{path}: {body}");
            assert!(
                !body.contains(FORMAT_FIELD_MESSAGE),
                "shown at the control only: {path}: {body}"
            );
        }
        assert_eq!(
            stored_draft(&state, "0801d").await.get("additionalMaterial"),
            Some(&serde_json::json!(["www.dasch.swiss"])),
            "the value is stored as typed"
        );
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
    }

    #[tokio::test]
    async fn a_format_refusal_names_a_field_of_another_section_with_a_link_to_it() {
        let (_, app, session) = a_depositor_on("section-format-elsewhere").await;
        let save = format!("{UNFORMATTED_LINK}&{INTENT}={}", page::SAVE);
        as_session(&app, enhanced(DATASET, &save), &session).await;

        let elsewhere = body_string(
            as_session(
                &app,
                enhanced(OVERVIEW, &format!("name=A+New+Title&{INTENT}={}", page::SUBMIT)),
                &session,
            )
            .await,
        )
        .await;
        assert!(elsewhere.contains(SUBMIT_REFUSED_FORMAT), "{elsewhere}");
        assert!(
            elsewhere.contains(FORMAT_FIELD_MESSAGE),
            "named in another section's list: {elsewhere}"
        );
        assert!(elsewhere.contains(DATASET), "with a link to its section: {elsewhere}");
    }

    #[tokio::test]
    async fn a_save_holding_a_value_submit_would_refuse_warns_and_links_it_from_every_section() {
        let (_, app, session) = a_depositor_on("section-format-saved-notice").await;
        let warning = "1 value needs fixing before you can submit for review.";
        let save = format!("{UNFORMATTED_LINK}&{INTENT}={}", page::SAVE);

        // The save's answer: the warning in the live region and a link to the control.
        let here = body_string(as_session(&app, enhanced(DATASET, &save), &session).await).await;
        let live = here.find(r#"aria-live="polite""#).expect("the live region");
        assert!(here[live..].contains(warning), "{here}");
        assert!(here.contains(r##"href="#additionalMaterial.r0""##), "{here}");

        // A save in another section counts the value too, linked to its section's control.
        let overview = format!("name=A+New+Title&{INTENT}={}", page::SAVE);
        let elsewhere = body_string(as_session(&app, enhanced(OVERVIEW, &overview), &session).await).await;
        assert!(elsewhere.contains(warning), "{elsewhere}");
        assert!(
            elsewhere.contains(&format!(r#"href="{DATASET}#additionalMaterial.r0""#)),
            "{elsewhere}"
        );

        // Fixed, the save is a plain success again.
        let fixed = format!(
            "additionalMaterial.row=r0&additionalMaterial.r0=https://www.dasch.swiss&{INTENT}={}",
            page::SAVE
        );
        let clean = body_string(as_session(&app, enhanced(DATASET, &fixed), &session).await).await;
        assert!(clean.contains("Draft saved."), "{clean}");
        assert!(!clean.contains("needs fixing"), "{clean}");
    }

    fn over_the_cap() -> String {
        "x".repeat(SHORT_DESCRIPTION_MAX + 50)
    }

    fn too_long_message() -> String {
        format!("Short description must be {SHORT_DESCRIPTION_MAX} characters or fewer.")
    }

    fn marks_textarea(body: &str, control: &str) -> bool {
        body.split("<textarea")
            .find(|textarea| textarea.contains(&format!(r#"name="{control}""#)))
            .is_some_and(|textarea| textarea.contains(r#"aria-invalid="true""#))
    }

    #[tokio::test]
    async fn a_value_over_the_cap_is_stored_flagged_at_the_control_and_counted_in_the_saved_notice() {
        let (state, app, session) = a_depositor_on("section-too-long-save").await;
        let save = format!("shortDescription={}&{INTENT}={}", over_the_cap(), page::SAVE);

        let saved = as_session(&app, enhanced(OVERVIEW, &save), &session).await;
        assert_eq!(saved.status(), StatusCode::OK);
        let body = body_string(saved).await;

        assert_eq!(
            stored_draft(&state, "0801d").await.get("shortDescription"),
            Some(&serde_json::json!(over_the_cap())),
            "no hard stop: the whole paste is kept"
        );
        assert!(marks_textarea(&body, "shortDescription"), "{body}");
        assert!(body.contains(&too_long_message()), "{body}");
        assert!(
            body.contains("1 value needs fixing before you can submit for review."),
            "{body}"
        );
        assert!(body.contains(r##"href="#shortDescription""##), "{body}");

        let elsewhere = format!("name=A+New+Title&{INTENT}={}", page::SAVE);
        let body = body_string(as_session(&app, enhanced(DATASET, &elsewhere), &session).await).await;
        assert!(body.contains("1 value needs fixing"), "{body}");
        assert!(body.contains(&format!(r#"href="{OVERVIEW}#shortDescription""#)), "{body}");
    }

    #[tokio::test]
    async fn submitting_a_value_over_the_cap_is_refused_at_the_control_and_nothing_is_submitted() {
        let (state, app, session) = a_depositor_on("section-too-long-submit").await;
        let submit = format!("shortDescription={}&{INTENT}={}", over_the_cap(), page::SUBMIT);

        for (path, request) in [
            ("first", enhanced(OVERVIEW, &submit)),
            ("again", enhanced(OVERVIEW, &submit)),
        ] {
            let body = body_string(as_session(&app, request, &session).await).await;
            assert!(body.contains(SUBMIT_REFUSED_FORMAT), "{path}: {body}");
            assert!(marks_textarea(&body, "shortDescription"), "{path}: {body}");
            assert!(body.contains(&too_long_message()), "{path}: {body}");
            assert!(body.contains(" autofocus"), "{path}: focus moves to the control: {body}");
        }
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_refused_submit_focuses_an_over_cap_value_ahead_of_a_later_bad_link() {
        let (_, app, session) = a_depositor_on("section-too-long-focus-order").await;
        let submit = format!(
            "shortDescription={}&secondaryUrl=not-a-link&{INTENT}={}",
            over_the_cap(),
            page::SUBMIT
        );

        for (path, request) in [
            ("first", enhanced(OVERVIEW, &submit)),
            ("again", enhanced(OVERVIEW, &submit)),
        ] {
            let body = body_string(as_session(&app, request, &session).await).await;
            assert!(body.contains(SUBMIT_REFUSED_FORMAT), "{path}: {body}");
            assert_eq!(body.matches(" autofocus").count(), 1, "{path}: one control only: {body}");
            let textarea = body
                .split("<textarea")
                .find(|textarea| textarea.contains(r#"name="shortDescription""#))
                .expect("the textarea");
            let textarea = textarea.split("</textarea>").next().unwrap();
            assert!(textarea.contains(" autofocus"), "{path}: {textarea}");
            let url = body
                .split("<input")
                .find(|input| input.contains(r#"name="secondaryUrl""#))
                .expect("the secondaryUrl control");
            assert!(!url.split('>').next().unwrap().contains("autofocus"), "{path}: {url}");
        }
    }

    #[tokio::test]
    async fn a_project_published_over_the_cap_still_submits_an_unrelated_change() {
        let (state, _) = test_state("section-too-long-published").await;
        let published = state.published.get("0850").expect("0850 is committed");
        let kept = published.short_description.clone();
        assert!(kept.chars().count() > SHORT_DESCRIPTION_MAX, "0850 is published over the cap");
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0850"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let submit = format!(
            "name=An+unrelated+new+title&shortDescription={}&{INTENT}={}",
            urlencoding(&kept),
            page::SUBMIT
        );
        let body =
            body_string(as_session(&app, enhanced("/editor/projects/0850/sections/overview", &submit), &session).await)
                .await;

        assert!(!body.contains(SUBMIT_REFUSED_FORMAT), "{body}");
        assert!(!marks_textarea(&body, "shortDescription"), "{body}");
        assert!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0850")
                .await
                .unwrap()
                .is_some(),
            "the submission went through: {body}"
        );
    }

    #[tokio::test]
    async fn a_refused_submit_focuses_the_first_control_holding_a_finding_and_a_save_does_not() {
        let (_, app, session) = a_depositor_on("section-format-focus").await;
        let submit = format!("{UNFORMATTED_LINK}&{INTENT}={}", page::SUBMIT);
        let save = format!("{UNFORMATTED_LINK}&{INTENT}={}", page::SAVE);

        for (path, request) in [
            ("first", enhanced(DATASET, &submit)),
            ("again", enhanced(DATASET, &submit)),
        ] {
            let body = body_string(as_session(&app, request, &session).await).await;
            let input = body
                .split("<input")
                .find(|input| input.contains(r#"name="additionalMaterial.r0""#))
                .expect("the control");
            assert!(input.contains("autofocus"), "{path}: {input}");
            assert_eq!(body.matches(" autofocus").count(), 1, "{path}: one control only");
        }
        let saved = body_string(as_session(&app, enhanced(DATASET, &save), &session).await).await;
        assert!(!saved.contains(" autofocus"), "a save moves no focus: {saved}");
    }

    #[tokio::test]
    async fn a_refused_submit_focuses_past_a_field_rdu_accepted() {
        // `url` comes before `secondaryUrl` and, accepted, renders no control; a scalar's finding
        // is read from the draft, not from the posted body.
        let (state, _) = test_state("section-format-focus-accepted").await;
        let user = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let session = a_session(&state, user.id).await;
        returned_with_accepted(&state, user.id, "url").await;
        let mut draft = stored_draft(&state, "0801d").await;
        draft.set_url_slot(editor_core::draft::UrlSlot::Primary, Some("www.dasch.swiss"));
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord {
                shortcode: "0801d".to_string(),
                payload: serde_json::to_string(&draft).unwrap(),
                updated_by: Some(user.id),
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
        )
        .await
        .unwrap();
        let app = test_app(&state);

        let submit = format!("secondaryUrl=www.example.org&{INTENT}={}", page::SUBMIT);
        let body = body_string(as_session(&app, enhanced(OVERVIEW, &submit), &session).await).await;

        assert!(body.contains(SUBMIT_REFUSED_FORMAT), "{body}");
        let input = body
            .split("<input")
            .find(|input| input.contains(r#"name="secondaryUrl""#))
            .expect("the control");
        assert!(input.contains("autofocus"), "{input}");
    }

    #[tokio::test]
    async fn a_format_refusal_names_a_field_here_that_rdu_accepted() {
        // An accepted field renders as text, so this section has no control to show it at.
        let (state, _) = test_state("section-format-accepted").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with_accepted(&state, user.id, "additionalMaterial").await;
        let mut draft = stored_draft(&state, "0801d").await;
        draft.set("additionalMaterial", serde_json::json!(["www.dasch.swiss"]));
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord {
                shortcode: "0801d".to_string(),
                payload: serde_json::to_string(&draft).unwrap(),
                updated_by: Some(user.id),
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
        )
        .await
        .unwrap();
        let app = test_app(&state);

        let body =
            body_string(as_session(&app, enhanced(DATASET, &format!("{INTENT}={}", page::SUBMIT)), &session).await)
                .await;

        assert!(body.contains(SUBMIT_REFUSED_FORMAT), "{body}");
        assert!(body.contains(FORMAT_FIELD_MESSAGE), "named beside its value: {body}");
    }

    #[tokio::test]
    async fn an_autosave_stores_a_value_without_its_format_and_shows_no_error_for_it() {
        let (state, app, session) = a_depositor_on("section-format-autosave").await;

        let body = body_string(as_session(&app, enhanced(DATASET, UNFORMATTED_LINK), &session).await).await;

        assert!(body.contains(r#"name="additionalMaterial.r0""#), "the control renders: {body}");
        assert!(!marks(&body, "additionalMaterial.r0"), "{body}");
        assert_eq!(
            stored_draft(&state, "0801d").await.get("additionalMaterial"),
            Some(&serde_json::json!(["www.dasch.swiss"]))
        );
    }

    #[tokio::test]
    async fn an_autosave_stores_a_short_description_over_its_cap_whole_and_shows_no_error_for_it() {
        let (state, app, session) = a_depositor_on("section-cap-autosave").await;
        let over = over_the_cap();

        let body =
            body_string(as_session(&app, enhanced(OVERVIEW, &format!("shortDescription={over}")), &session).await)
                .await;

        assert!(!marks_textarea(&body, "shortDescription"), "{body}");
        assert_eq!(
            stored_draft(&state, "0801d").await.get("shortDescription"),
            Some(&serde_json::json!(over))
        );
    }

    #[tokio::test]
    async fn an_explicit_save_still_drops_a_row_with_nothing_storable() {
        let (_state, app, session) = a_depositor_on("section-save-drops-row").await;

        let form = format!("{UNESCO_ENTRY_WITHOUT_LINK}&{INTENT}={}", page::SAVE);
        let body = body_string(as_session(&app, enhanced(DATASET, &form), &session).await).await;

        assert!(!body.contains(r#"name="disciplines.r0.kind""#), "{body}");
    }

    #[tokio::test]
    async fn an_autosave_keeps_the_funding_variant_just_chosen() {
        let (_state, app, session) = a_depositor_on("section-autosave-funding").await;

        let response = as_session(
            &app,
            enhanced("/editor/projects/0801d/sections/access", "funding.kind=text&funding.text="),
            &session,
        )
        .await;
        let body = body_string(response).await;

        assert!(body.contains(r#"name="funding.kind" value="text" checked"#), "{body}");
    }

    #[tokio::test]
    async fn removing_a_row_drops_it_from_the_stored_list() {
        // The removal *is* the applier seeing one fewer key: there is no
        // separate delete, which is what keeps a row action in step with a save.
        let (state, app, session) = a_depositor_on("section-remove-row").await;
        let published = state.published.get("0801d").expect("0801d");
        assert!(published.keywords.len() >= 2, "0801d was chosen for having several keywords");

        // Post every row, then remove the first.
        let mut form = String::new();
        for (position, keyword) in published.keywords.iter().enumerate() {
            form.push_str(&format!("&keywords.row=r{position}"));
            for (tag, text) in keyword.iter() {
                form.push_str(&format!(
                    "&keywords.r{position}.lang={tag}&keywords.r{position}.text={}",
                    urlencoding(text)
                ));
            }
        }
        let response = as_session(
            &app,
            enhanced(&format!("{DATASET}/fields/keywords/r0/remove"), form.trim_start_matches('&')),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);

        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        let stored: serde_json::Value = serde_json::from_str(&draft.payload).unwrap();
        assert_eq!(
            stored.get("keywords").and_then(|k| k.as_array()).map(Vec::len),
            Some(published.keywords.len() - 1),
            "{}",
            draft.payload
        );
    }

    #[tokio::test]
    async fn removing_the_last_row_clears_the_field_rather_than_leaving_it() {
        // The marker case. With no `{field}.row` left in the body the applier
        // reads the field as absent and leaves it alone, so removing the only
        // row would not stick — the handler re-adds the empty marker for
        // exactly that reason.
        let (state, app, session) = a_depositor_on("section-remove-last-row").await;

        let response = as_session(
            &app,
            enhanced(
                &format!("{DATASET}/fields/keywords/r0/remove"),
                "keywords.row=r0&keywords.r0.lang=en&keywords.r0.text=only",
            ),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);

        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        let stored: serde_json::Value = serde_json::from_str(&draft.payload).unwrap();
        assert!(
            stored.get("keywords").is_none(),
            "the last removal must stick: {}",
            draft.payload
        );
    }

    #[tokio::test]
    async fn the_row_routes_serve_a_string_row_field_too() {
        // One row protocol for both row shapes: `additionalMaterial` holds
        // plain strings rather than language maps, and shares the tile, the
        // hidden `{field}.row` key, the empty marker and these two routes. A
        // second set of routes for it would be a second place for the audience
        // gate and the lock check to drift.
        let (state, app, session) = a_depositor_on("section-string-rows").await;

        let added = as_session(
            &app,
            enhanced(
                &format!("{DATASET}/fields/additionalMaterial/add"),
                "additionalMaterial.row=r0&additionalMaterial.r0=https%3A%2F%2Ffirst.example%2F",
            ),
            &session,
        )
        .await;
        assert_eq!(added.status(), StatusCode::OK);
        let body = body_string(added).await;
        assert!(body.contains("https://first.example/"), "the filled row survives: {body}");
        assert!(body.contains(r#"name="additionalMaterial.r1""#), "a blank row is added: {body}");
        // Labelled by what the row holds, not "Link": the hint carries the URL cue.
        assert!(
            body.contains(
                r#"<label class="field-label sr-only" for="additionalMaterial.r0">Additional material 1</label>"#
            ),
            "{body}"
        );
        assert!(!body.contains("Link 1"), "{body}");

        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        let stored: serde_json::Value = serde_json::from_str(&draft.payload).unwrap();
        assert_eq!(
            stored.get("additionalMaterial"),
            Some(&serde_json::json!(["https://first.example/"])),
            "{}",
            draft.payload
        );

        let removed = as_session(
            &app,
            enhanced(
                &format!("{DATASET}/fields/additionalMaterial/r0/remove"),
                "additionalMaterial.row=r0&additionalMaterial.r0=https%3A%2F%2Ffirst.example%2F",
            ),
            &session,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        let stored: serde_json::Value = serde_json::from_str(&draft.payload).unwrap();
        assert!(
            stored.get("additionalMaterial").is_none(),
            "the last removal sticks: {}",
            draft.payload
        );
    }

    #[tokio::test]
    async fn a_depositor_cannot_reach_the_rdu_only_row_field() {
        // `documentationMaterial` is a string-row field like the one above, and
        // RDU-only. The URL names the field, so `fields_for` is the only thing
        // between a depositor and writing it.
        let (state, app, session) = a_depositor_on("section-rdu-row-field").await;
        let response = as_session(
            &app,
            enhanced(
                &format!("{DATASET}/fields/documentationMaterial/add"),
                "documentationMaterial.row=r0&documentationMaterial.r0=https%3A%2F%2Fdocs.example%2F",
            ),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was written"
        );
    }

    #[tokio::test]
    async fn a_row_action_on_a_field_the_reader_may_not_write_is_a_404() {
        // The URL names the field, so without the `fields_for` check it is a way
        // to reach an RDU-only or a display-only field. `documentationMaterial`
        // is RDU-only; `howToCite` is display-only and in another section.
        let (_state, app, session) = a_depositor_on("section-row-forbidden").await;
        for field in ["documentationMaterial", "howToCite", "provenance", "nonsense"] {
            let response = as_session(&app, enhanced(&format!("{DATASET}/fields/{field}/add"), ""), &session).await;
            assert_eq!(
                response.status(),
                StatusCode::NOT_FOUND,
                "{field} should not be reachable as a repeatable field"
            );
        }
    }

    #[tokio::test]
    async fn a_search_offers_matches_stores_the_body_and_changes_no_reference() {
        // The picker's whole round trip: type a name, which runs the type-ahead, choose a match.
        // The search changes no reference of its own.
        let (state, app, session) = a_depositor_on("section-agent-search").await;
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";

        // A contact point that resolves, saved through the form.
        as_session(
            &app,
            enhanced(CONTRIBUTORS, "contactPoint.row=r0&contactPoint.r0=organization-008"),
            &session,
        )
        .await;

        // Search from that row, as the box's type-ahead does.
        let searched = body_string(
            as_session(
                &app,
                get(&format!("{CONTRIBUTORS}/agents?for=contactPoint.r0&q=Bernoulli")),
                &session,
            )
            .await,
        )
        .await;
        assert!(
            searched.contains("choose-agent:contactPoint.r0:"),
            "the search offers matches: {searched}"
        );
        // A search decides nothing: the stored reference is still the one that was there.
        let after_search = stored_draft(&state, "0801d").await;
        assert_eq!(
            after_search.get("contactPoint"),
            Some(&serde_json::json!(["organization-008"])),
            "a search must not change a reference"
        );

        // Now choose a match: the button posts the whole form, the stored id and the query still in
        // it.
        let chose = body_string(
            as_session(
                &app,
                enhanced(
                    CONTRIBUTORS,
                    "contactPoint.row=r0&contactPoint.r0=organization-008&contactPoint.r0.q=Bernoulli\
                     &intent=choose-agent:contactPoint.r0:organization-002",
                ),
                &session,
            )
            .await,
        )
        .await;
        assert!(!chose.contains("choose-agent:contactPoint.r0:"), "the list closes: {chose}");
        assert_eq!(
            stored_draft(&state, "0801d").await.get("contactPoint"),
            Some(&serde_json::json!(["organization-002"])),
            "the chosen id is what lands in the draft"
        );
    }

    #[tokio::test]
    async fn adding_an_agent_stores_a_new_contributor_row_and_a_new_contact_point() {
        let (state, app, session) = a_depositor_on("section-add-agent").await;
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";

        let added = as_session(
            &app,
            enhanced(
                CONTRIBUTORS,
                "attributions.row=r0&attributions.r0.contributor=person-001&attributions.r0.role=Author\
                 &attributions.new.q=Berton&intent=add-agent:attributions:person-025",
            ),
            &session,
        )
        .await;
        assert_eq!(added.status(), StatusCode::OK, "stored like a save");
        assert_eq!(
            stored_draft(&state, "0801d").await.get("attributions"),
            Some(&json!([
                {"contributor": "person-001", "contributorType": ["Author"]},
                {"contributor": "person-025", "contributorType": []},
            ])),
            "the appended row follows the existing one"
        );

        as_session(
            &app,
            enhanced(
                CONTRIBUTORS,
                "contactPoint.row=r0&contactPoint.r0=organization-008&intent=add-agent:contactPoint:organization-002",
            ),
            &session,
        )
        .await;
        assert_eq!(
            stored_draft(&state, "0801d").await.get("contactPoint"),
            Some(&json!(["organization-008", "organization-002"]))
        );
    }

    #[tokio::test]
    async fn changing_an_agent_re_renders_with_the_search_open_and_never_redirects() {
        let (state, app, session) = a_depositor_on("section-change-agent").await;
        let body = "attributions.row=r0&attributions.r0.contributor=person-001&attributions.r0.role=Author\
                    &intent=change-agent:attributions.r0.contributor";

        let response = as_session(&app, enhanced("/editor/projects/0801d/sections/contributors", body), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "a redirect would lose the open search");
        assert_eq!(location(&response), None);
        assert_eq!(
            stored_draft(&state, "0801d").await.get("attributions"),
            Some(&json!([{"contributor": "person-001", "contributorType": ["Author"]}])),
            "stored like a search"
        );
    }

    #[tokio::test]
    async fn removing_a_role_stores_the_row_without_that_role() {
        let (state, app, session) = a_depositor_on("section-remove-role").await;

        as_session(
            &app,
            enhanced(
                "/editor/projects/0801d/sections/contributors",
                "attributions.row=r0&attributions.r0.contributor=person-001&attributions.r0.role=Author\
                 &attributions.r0.role=Data+Curator&attributions.r0.role=&intent=remove-role:attributions.r0:Author",
            ),
            &session,
        )
        .await;
        assert_eq!(
            stored_draft(&state, "0801d").await.get("attributions"),
            Some(&json!([{"contributor": "person-001", "contributorType": ["Data Curator"]}]))
        );
    }

    const AGENTS: &str = "/editor/projects/0801d/sections/contributors/agents";

    #[tokio::test]
    async fn the_agent_search_answers_options_and_writes_nothing() {
        let (state, app, session) = a_depositor_on("section-agent-fragment").await;
        as_session(
            &app,
            enhanced(
                "/editor/projects/0801d/sections/contributors",
                "attributions.row=r0&attributions.r0.contributor=person-001",
            ),
            &session,
        )
        .await;
        let before = DraftRepository::find(&*state.editor, "0801d").await.expect("read");
        assert!(before.is_some(), "a draft is stored to compare against");

        let response = as_session(&app, get(&format!("{AGENTS}?for=attributions.new&q=person-00")), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response.headers().get("content-type").and_then(|value| value.to_str().ok());
        assert!(
            content_type.is_some_and(|value| value.starts_with("text/html")),
            "{content_type:?}"
        );
        let fragment = body_string(response).await;
        assert!(fragment.contains(r#"value="add-agent:attributions:person-002""#), "{fragment}");
        assert!(
            !fragment.contains(r#"value="add-agent:attributions:person-001""#),
            "an agent the field holds is not offered again: {fragment}"
        );
        assert!(!fragment.contains("<html"), "the fragment only: {fragment}");

        // A search on a card is not an append: it excludes nothing and offers a choice.
        let card = body_string(
            as_session(
                &app,
                get(&format!(
                    "{AGENTS}?for=attributions.r0.contributor&q=person-001&datastar=%7B%7D"
                )),
                &session,
            )
            .await,
        )
        .await;
        assert!(
            card.contains(r#"value="choose-agent:attributions.r0.contributor:person-001""#),
            "{card}"
        );

        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.expect("read"),
            before,
            "a search changes neither the draft nor its stamp"
        );
    }

    #[tokio::test]
    async fn a_forged_append_search_on_a_field_that_cannot_append_offers_nothing_to_add() {
        let (_state, app, session) = a_depositor_on("section-agent-fragment-forged").await;
        let fragment = body_string(
            as_session(
                &app,
                get("/editor/projects/0801d/sections/access/agents?for=funding.new&q=organization"),
                &session,
            )
            .await,
        )
        .await;
        assert!(!fragment.contains("add-agent:"), "{fragment}");
        assert!(!fragment.contains("role=\"option\""), "{fragment}");

        // The funder's own picker still answers with a choice.
        let funder = body_string(
            as_session(
                &app,
                get("/editor/projects/0801d/sections/access/agents?for=funding.r0.funder-0&q=organization"),
                &session,
            )
            .await,
        )
        .await;
        assert!(funder.contains("choose-agent:funding.r0.funder-0:"), "{funder}");
    }

    #[tokio::test]
    async fn the_agent_search_answers_200_with_no_options_for_a_blank_or_over_long_query() {
        let (_state, app, session) = a_depositor_on("section-agent-fragment-edges").await;
        let over_long = "a".repeat(201);
        for query in ["", "%20%20", over_long.as_str()] {
            let response = as_session(&app, get(&format!("{AGENTS}?for=attributions.new&q={query}")), &session).await;
            assert_eq!(response.status(), StatusCode::OK, "q={query:?}");
            let fragment = body_string(response).await;
            assert!(!fragment.contains("role=\"option\""), "q={query:?}: {fragment}");
        }
        let missing = as_session(&app, get(&format!("{AGENTS}?for=attributions.new")), &session).await;
        assert_eq!(missing.status(), StatusCode::OK, "no q at all is a blank one");
    }

    #[tokio::test]
    async fn the_agent_search_refuses_a_picker_the_section_does_not_have() {
        let (_state, app, session) = a_depositor_on("section-agent-fragment-refused").await;
        for target in [
            "for=nosuchfield.new",
            "for=a%27b",
            "for=keywords.new",
            "for=",
            "",
            // A field of this section that has no agent picker.
            "for=provenance.new",
        ] {
            let response = as_session(&app, get(&format!("{AGENTS}?{target}&q=person")), &session).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{target}");
        }
        let long = format!("attributions.{}", "r".repeat(200));
        let response = as_session(&app, get(&format!("{AGENTS}?for={long}&q=person")), &session).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "a name over 200 characters");

        // A picker field of another section is not this section's.
        let elsewhere = as_session(
            &app,
            get("/editor/projects/0801d/sections/overview/agents?for=attributions.new&q=person"),
            &session,
        )
        .await;
        assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_agent_search_has_the_reach_and_sign_in_rules_of_the_section_page() {
        let (state, _) = test_state("section-agent-fragment-reach").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let signed_out = app
            .clone()
            .oneshot(get(&format!("{AGENTS}?for=attributions.new&q=person")))
            .await
            .expect("completes");
        assert_eq!(signed_out.status(), StatusCode::SEE_OTHER);
        assert!(location(&signed_out).is_some_and(|target| target.starts_with("/login?next=")));

        let other = as_session(
            &app,
            get("/editor/projects/0803/sections/contributors/agents?for=attributions.new&q=person"),
            &session,
        )
        .await;
        assert_eq!(other.status(), StatusCode::FORBIDDEN);
    }

    const VOCABULARY: &str = "/editor/projects/0801d/sections/dataset/vocabulary";

    fn switzerland() -> &'static editor_core::vocabulary::Entry {
        editor_core::vocabulary::places()
            .iter()
            .find(|entry| entry.text == "Switzerland")
            .expect("the bundled places hold Switzerland")
    }

    #[tokio::test]
    async fn the_vocabulary_search_answers_options_and_writes_nothing() {
        let (state, app, session) = a_depositor_on("section-vocabulary-fragment").await;
        as_session(&app, enhanced(DATASET, "spatialCoverage.row=r0"), &session).await;
        let before = DraftRepository::find(&*state.editor, "0801d").await.expect("read");
        assert!(before.is_some(), "a draft is stored to compare against");

        let response = as_session(
            &app,
            get(&format!("{VOCABULARY}?for=spatialCoverage.r0.pick&q=switz")),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response.headers().get("content-type").and_then(|value| value.to_str().ok());
        assert!(
            content_type.is_some_and(|value| value.starts_with("text/html")),
            "{content_type:?}"
        );
        let fragment = body_string(response).await;
        assert!(
            fragment.contains(&format!(r#"value="pick:spatialCoverage.r0:{}""#, switzerland().pick_value())),
            "{fragment}"
        );
        assert!(!fragment.contains("<html"), "the fragment only: {fragment}");

        let disciplines = body_string(
            as_session(&app, get(&format!("{VOCABULARY}?for=disciplines.r0.pick&q=10404")), &session).await,
        )
        .await;
        assert!(disciplines.contains(r#"role="group""#), "{disciplines}");
        assert!(disciplines.contains("pick:disciplines.r0:10404"), "{disciplines}");

        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.expect("read"),
            before,
            "a search changes neither the draft nor its stamp"
        );
    }

    #[tokio::test]
    async fn the_vocabulary_search_answers_200_with_no_options_for_a_blank_query() {
        let (_state, app, session) = a_depositor_on("section-vocabulary-fragment-blank").await;
        for target in ["q=", "q=%20%20", ""] {
            let response = as_session(
                &app,
                get(&format!("{VOCABULARY}?for=spatialCoverage.r0.pick&{target}")),
                &session,
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK, "{target:?}");
            let fragment = body_string(response).await;
            assert!(!fragment.contains("role=\"option\""), "{target:?}: {fragment}");
        }
    }

    #[tokio::test]
    async fn the_vocabulary_search_refuses_a_picker_the_section_does_not_have() {
        let (_state, app, session) = a_depositor_on("section-vocabulary-fragment-refused").await;
        for target in [
            // A field without a list, a field of another section, and names that are no picker.
            "for=keywords.r0.pick",
            "for=attributions.r0.pick",
            "for=spatialCoverage.r0",
            "for=spatialCoverage.pick",
            "for=nosuchfield.r0.pick",
            "for=spatialCoverage.%27.pick",
            "for=",
            "",
        ] {
            let response = as_session(&app, get(&format!("{VOCABULARY}?{target}&q=switz")), &session).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{target}");
        }
    }

    #[tokio::test]
    async fn a_vocabulary_pick_stores_the_committed_shape() {
        let (state, app, session) = a_depositor_on("section-vocabulary-pick").await;
        let place = switzerland();
        let period = editor_core::vocabulary::periods()
            .iter()
            .find(|entry| entry.text == entry.text.trim())
            .expect("a bundled period whose text has no surrounding space");

        let response = as_session(
            &app,
            enhanced(
                DATASET,
                &format!(
                    "spatialCoverage.row=r0&intent={}",
                    urlencoding(&format!("pick:spatialCoverage.r0:{}", place.pick_value()))
                ),
            ),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            stored_draft(&state, "0801d").await.get("spatialCoverage"),
            Some(&json!([{"type": "Geonames", "url": place.url, "text": "Switzerland"}]))
        );

        as_session(
            &app,
            enhanced(
                DATASET,
                &format!(
                    "temporalCoverage.row=r0&temporalCoverage.r0.kind=text&intent={}",
                    urlencoding(&format!("pick:temporalCoverage.r0:{}", period.pick_value()))
                ),
            ),
            &session,
        )
        .await;
        assert_eq!(
            stored_draft(&state, "0801d").await.get("temporalCoverage"),
            Some(&json!([{"type": period.type_, "url": period.url, "text": period.text}])),
            "the detail line is never stored"
        );

        as_session(
            &app,
            enhanced(
                DATASET,
                "disciplines.row=r0&disciplines.r0.kind=text&intent=pick:disciplines.r0:10404",
            ),
            &session,
        )
        .await;
        assert_eq!(
            stored_draft(&state, "0801d").await.get("disciplines"),
            Some(&json!([{"en": "10404 Visual arts and Art history"}]))
        );
    }

    #[tokio::test]
    async fn an_enhanced_pick_renders_the_stored_value_in_the_row_and_clears_the_search() {
        let (_state, app, session) = a_depositor_on("section-vocabulary-pick-enhanced").await;
        let body = format!(
            "spatialCoverage.row=r0&intent={}",
            urlencoding(&format!("pick:spatialCoverage.r0:{}", switzerland().pick_value()))
        );
        let response = as_session(&app, enhanced(DATASET, &body), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let fragment = body_string(response).await;
        let control = |name: &str| {
            let at = fragment
                .find(&format!(r#"name="{name}""#))
                .unwrap_or_else(|| panic!("{name}: {fragment}"));
            let end = fragment[at..].find('>').map_or(fragment.len(), |end| at + end);
            fragment[at..end].to_string()
        };
        assert!(
            control("spatialCoverage.r0.ref.label").contains(r#"value="Switzerland""#),
            "{fragment}"
        );
        let query = control("spatialCoverage.r0.pick.q");
        assert!(
            !query.contains("value=\"") || query.contains(r#"value="""#),
            "the search is empty: {query}"
        );
    }

    #[tokio::test]
    async fn every_add_and_remove_control_the_form_renders_resolves() {
        // Posted to the URLs the pages themselves draw, over every section a depositor sees,
        // rather than to hand-written paths for the fields someone remembered.
        //
        // The narrower version of this — naming `keywords` and `alternativeNames` — passed while
        // eleven of the twenty-three controls answered `404` and threw the form away with it:
        // `disciplines`, `spatialCoverage`, `temporalCoverage`, `publications` and `funding` all
        // rendered an add button that `row_action`'s shape allowlist did not accept. `has_rows`
        // is exhaustive so the shapes cannot drift apart again, and this is what checks that the
        // route agrees with the markup.
        let (_state, app, session) = a_depositor_on("section-row-actions-resolve").await;

        let mut checked = 0;
        for section in registry::sections_for(Audience::Everyone) {
            let url = format!("/editor/projects/0801d/sections/{}", section.id);
            let rendered = body_string(as_session(&app, get(&url), &session).await).await;
            let mut actions: Vec<&str> = rendered
                .split(r#"formaction=""#)
                .skip(1)
                .filter_map(|rest| rest.split('"').next())
                .collect();
            actions.sort_unstable();
            actions.dedup();
            for action in actions {
                let status = as_session(&app, enhanced(action, ""), &session).await.status();
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{} renders {action}, which answers {status}",
                    section.id
                );
                checked += 1;
            }
        }
        // The count is asserted so a registry change that stops rendering row controls entirely
        // cannot make this test vacuous.
        assert!(checked >= 20, "only {checked} row controls were found to post to");
    }

    #[tokio::test]
    async fn a_row_action_against_a_project_in_review_is_refused() {
        // The lock is re-checked here and not only on the save path: a row
        // action is a write, and it resolves through the same `context()`.
        let (state, _) = test_state("section-row-locked").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_submission(&state, "0801d", user.id, SubmissionState::Submitted).await;

        let response = as_session(
            &app,
            enhanced(&format!("{DATASET}/fields/keywords/add"), "keywords.row=r0"),
            &session,
        )
        .await;
        let body = body_string(response).await;
        assert!(body.contains("in review"), "{body}");
        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was written"
        );
    }

    #[tokio::test]
    async fn a_save_carrying_more_values_than_the_cap_is_refused_and_writes_nothing() {
        // The cap a depositor can see, and the reason it is on the save path
        // and not only on submit: an applier truncates at
        // `MAX_VALUES_PER_FIELD`, so an over-cap save would store the
        // truncated value and the submit after it would see a draft already
        // within the cap and pass. Refusing the write is what makes "nothing
        // was saved" true.
        let (state, _) = test_state("section-save-over-cap").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let mut form = String::from("name=A+New+Title");
        for n in 0..=editor_core::form::MAX_VALUES_PER_FIELD {
            form.push_str(&format!("&description.l{n}=text"));
        }
        let response = as_session(&app, enhanced(OVERVIEW, &form), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "a refusal answers 200, or Datastar drops it");
        let body = body_string(response).await;
        assert!(body.contains("more values than this form accepts"), "{body}");
        assert!(body.contains("Description"), "the field is named: {body}");
        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was written, including the name that was fine"
        );
    }

    #[tokio::test]
    async fn a_save_at_exactly_the_cap_is_accepted() {
        // The boundary in the direction that matters: a cap that refused at its
        // own limit would be off by one against the number the refusal states.
        let (state, _) = test_state("section-save-at-cap").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let mut form = String::from("name=A+New+Title");
        for n in 0..editor_core::form::MAX_VALUES_PER_FIELD {
            form.push_str(&format!("&description.l{n}=text"));
        }
        let response = as_session(&app, enhanced(OVERVIEW, &form), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "a save at the cap is accepted");
        assert!(DraftRepository::find(&*state.editor, "0801d").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn submitting_an_agent_reference_that_resolves_to_nobody_is_refused() {
        // The applier stores whatever id arrives, because a draft may hold a
        // value that does not validate. This is what stops it
        // reaching a published file, where the public project page would render
        // a bare `person-99999`.
        let (state, _) = test_state("section-unknown-agent").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";

        let response = as_session(
            &app,
            enhanced(CONTRIBUTORS, "contactPoint.row=r0&contactPoint.r0=person-99999&intent=submit"),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "a refusal re-renders");
        let body = body_string(response).await;
        assert!(body.contains("person-99999"), "the offending id is named: {body}");
        assert!(body.contains("not a person or organisation the repository knows"), "{body}");
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
    }

    #[tokio::test]
    async fn submitting_a_reference_that_resolves_is_accepted() {
        // The other half: a real id passes the gate, so the refusal above is
        // about resolution and not about the field being touched at all.
        let (state, _) = test_state("section-known-agent").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";

        let response = as_session(
            &app,
            enhanced(
                CONTRIBUTORS,
                "contactPoint.row=r0&contactPoint.r0=organization-008&intent=submit",
            ),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "the submission is recorded");
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        assert!(submission.payload.contains("organization-008"), "{}", submission.payload);
    }

    #[tokio::test]
    async fn submitting_a_typed_placeholder_sentinel_is_refused_with_a_field_error() {
        // The dead end the architecture doc carried as an open `[!NOTE]`: typing
        // the word stores something the platform reads as "no value", the
        // control then renders empty, and an empty submit will not clear it.
        // Typed through the form, because that is the only way a depositor
        // reaches it — and `provenance` is `WhenCleared::Drop`, where clearing
        // removes the member, so the sentinel cannot have come from clearing.
        let (state, _) = test_state("section-submit-sentinel").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(DATASET, "provenance=MISSING&intent=submit"), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "a refusal re-renders");
        let body = body_string(response).await;
        assert!(body.contains("reserved here for a value that is not filled in"), "{body}");
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
        // The draft keeps it, so the depositor sees what they typed and can fix
        // it — a refusal costs the submission, never the editing.
        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(draft.payload.contains("MISSING"), "{}", draft.payload);
    }

    #[tokio::test]
    async fn submitting_a_language_the_list_does_not_know_is_refused_naming_it() {
        // "Hungarian" resolves to a code; "Belgian" is no listed language, so the widget keeps it
        // as typed. A save stores both, and only the submit is refused.
        let (state, _) = test_state("section-submit-unlisted-language").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced(DATASET, "dataLanguage=Hungarian%2C+Belgian&intent=submit"),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "a refusal re-renders");
        let body = body_string(response).await;
        assert!(
            body.contains("&quot;Belgian&quot; is not in the language list.</div>"),
            "{body}"
        );
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        let stored: serde_json::Value = serde_json::from_str(&draft.payload).expect("the draft is JSON");
        assert_eq!(
            stored["dataLanguage"],
            serde_json::json!(["hu", "Belgian"]),
            "{}",
            draft.payload
        );
    }

    #[tokio::test]
    async fn submitting_a_project_whose_end_date_is_a_sentinel_is_not_refused_for_it() {
        // The other half, and the reason the check reads the declared shape rather than the value:
        // `endDate` is `WhenCleared::Placeholder`, so `"MISSING"` is what the editor writes
        // when a depositor clears it, and published projects hold it. Refusing it would
        // make every ongoing project unsubmittable.
        let (state, _) = test_state("section-submit-sentinel-legit").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&endDate=&intent=submit"), &session).await;
        let body = body_string(response).await;
        assert!(!body.contains("reserved here for a value"), "{body}");
        assert!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_some(),
            "the submission should be recorded: {body}"
        );
    }

    #[tokio::test]
    async fn submitting_an_unresolvable_period_is_refused_with_a_field_error() {
        // Every `temporalCoverage` entry has to resolve, applied through the same function
        // `access-server validate` and `dpe-api-oai` use. Re-run on every submit,
        // which is what makes a resubmission revalidated rather than trusted
        // because it was reviewed once.
        let (state, _) = test_state("section-submit-invalid").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // Written straight to the draft: the gate reads what is stored.
        let mut draft = ProjectDraft::from_raw(state.published.get("0801d").expect("0801d"));
        draft.set("temporalCoverage", json!([{ "en": "A period nobody has enriched" }]));
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord {
                shortcode: "0801d".to_string(),
                payload: serde_json::to_string(&draft).unwrap(),
                updated_by: Some(user.id),
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
        )
        .await
        .unwrap();

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "a refusal re-renders rather than redirecting"
        );
        let body = body_string(response).await;
        assert!(
            body.contains("A period nobody has enriched"),
            "the offending value is named: {body}"
        );
        assert!(body.contains("ChronOntology"), "the escape route is named: {body}");
        // The form is sectioned and validation is whole-project, so the field
        // at fault is routinely not on the page the depositor submitted from.
        // Named per field only, the message would be nowhere at all and the
        // refusal would read as a dead end.
        assert!(
            body.contains("/editor/projects/0801d/sections/dataset"),
            "the section holding the field is linked: {body}"
        );

        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the draft survives");
        assert!(
            draft.payload.contains("A New Title"),
            "the refused post was still saved: {}",
            draft.payload
        );
    }

    #[tokio::test]
    async fn submitting_a_project_identical_to_what_is_published_is_refused() {
        // Allowed through, this locks the depositor's own form on a submission
        // a reviewer can only clear by rejecting it. The comparison is the one
        // the review surface renders from, so "changes nothing" means the same
        // thing in both places.
        let (state, _) = test_state("section-submit-unchanged").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let published = state.published.get("0801d").expect("0801d").name.clone();
        let body = format!("name={}&intent=submit", urlencoding(&published));
        let response = as_session(&app, enhanced(OVERVIEW, &body), &session).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            body_string(response).await.contains("nothing to submit"),
            "the reason is stated"
        );
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn submitting_while_a_submission_is_pending_is_refused() {
        // The form renders read-only, but the render is a `GET` and nothing
        // stops a `POST` arriving without one — the Back button onto a stale
        // form is the ordinary way in.
        let (state, _) = test_state("section-submit-locked").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_submission(&state, "0801d", user.id, SubmissionState::InReview).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert!(body_string(response).await.contains("in review"), "the reason is stated");
        // Still the one that was already there, not a second one and not a
        // replacement.
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the pending submission");
        assert_eq!(submission.payload, "{}");
    }

    #[tokio::test]
    async fn a_submit_that_loses_the_race_is_reported_rather_than_replacing_the_first() {
        // The unique index on `shortcode` is what enforces "one pending
        // submission per project". Reaching it means a submission arrived
        // between the read that rendered the form and this write, which is a
        // refusal to report — not a 500, and not a silent replacement.
        let db = open_test_db("section-submit-raced").await;
        let state = state_over(db.editor.clone());
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        // Inserted behind the handler's back, after the form was rendered.
        let racing = Submission {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            payload: r#"{"name":"somebody else"}"#.to_string(),
            // `Approved` so the lock check above does not catch it first: this
            // test is about the write, not about the form being read-only.
            state: SubmissionState::Approved,
            submitted_by: Some(user.id),
            submitted_at: Utc::now(),
            reviewed_by: None,
            reviewed_at: None,
            reviewer_note: None,
            review_state: None,
        };
        SubmissionRepository::create(&*db.editor, &racing).await.unwrap();

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        assert_eq!(response.status(), StatusCode::OK, "a refusal, not a 500");
        assert!(
            body_string(response).await.contains("already has a submission"),
            "the reason is stated"
        );
        let stored = SubmissionRepository::find_by_shortcode(&*db.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.id, racing.id, "the first submission is untouched");
    }

    #[tokio::test]
    async fn a_submit_refused_by_storage_leaves_the_draft_saved() {
        // The draft is written before the submission and by a different call,
        // so a storage failure on the submission must not cost the depositor
        // their editing as well as their submission.
        let db = open_test_db("section-submit-storage").await;
        let sound = state_over(db.editor.clone());
        let user = a_user(&sound, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&sound, user.id).await;
        let faulty = sound.with_store(Arc::new(FaultyStore::new(
            db.editor.clone(),
            Faults { submission_create: true, ..Faults::default() },
        )));
        let app = test_app(&faulty);

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            body_string(response).await.contains("could not be recorded"),
            "the reason is stated"
        );
        let draft = DraftRepository::find(&*db.editor, "0801d")
            .await
            .unwrap()
            .expect("the draft was still written");
        assert!(draft.payload.contains("A New Title"), "{}", draft.payload);
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*db.editor, "0801d").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn an_rdu_member_submitting_produces_a_submission_of_the_same_shape() {
        // `may_reach` is already true for every project for an RDU account, so the
        // direct-editing half was there; this is the half that makes the result reviewable.
        // Identical in shape means it is `Submitted` with no reviewer — an RDU submission is
        // not self-approving, because what it has to produce is a *pending* submission.
        let (state, _) = test_state("section-submit-rdu").await;
        let rdu = a_user(&state, "rdu@example.test", "An RDU Member", Group::Rdu, &[]).await;
        let session = a_session(&state, rdu.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "name=Edited+by+RDU&intent=submit"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);

        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("an RDU submission is a pending submission");
        assert_eq!(submission.state, SubmissionState::Submitted);
        assert_eq!(submission.submitted_by, Some(rdu.id));
        assert_eq!(submission.reviewed_by, None);
        assert_eq!(submission.reviewed_at, None);
    }

    #[tokio::test]
    async fn withdrawing_deletes_the_submission_and_records_the_round() {
        // A withdrawal leaves the draft, so the depositor keeps editing and can
        // submit again.
        let (state, _) = test_state("section-withdraw").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;
        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        let response = as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);

        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None
        );
        let rounds = ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap();
        assert_eq!(rounds.len(), 1);
        assert_eq!(rounds[0].outcome, ReviewOutcome::Withdrawn);
        assert_eq!(rounds[0].actor, Some(user.id));
        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the draft survives");
        assert_eq!(rounds[0].submitted_payload, Some(draft.payload), "what was submitted is kept");
    }

    #[tokio::test]
    async fn after_withdrawing_only_the_flash_shows_and_no_box_for_the_round_it_wrote() {
        // The withdrawal writes a Withdrawn round; a box for it would repeat
        // the flash now and report nothing on a later visit.
        let (state, _) = test_state("section-withdraw-one-box").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;
        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;

        let region = body_string(as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await).await;
        assert!(has_box(&region, "Submission withdrawn"), "{region}");
        assert!(!has_box(&region, "The submission was taken back"), "{region}");

        let later = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!has_box(&later, "Submission withdrawn"), "{later}");
        assert!(!has_box(&later, "The submission was taken back"), "{later}");
    }

    #[tokio::test]
    async fn the_form_is_editable_again_after_a_withdrawal() {
        // The observable point of a withdrawal: the depositor got their form back.
        // A withdrawal that left the lock in place would be indistinguishable
        // from one that failed.
        let (state, _) = test_state("section-withdraw-unlocks").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;
        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;
        let locked = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(locked.contains("Submitted for review"), "the premise of this test");

        as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!body.contains("Submitted for review"), "{body}");
        assert!(body.contains("Submit for review"), "the submit control is back: {body}");
    }

    /// The two accounts a concurrency test needs: both assigned to one project,
    /// which is the normal case rather than an edge one.
    async fn two_project_mates(state: &TestState) -> (crate::fixtures::User, String, crate::fixtures::User, String) {
        let first = a_user(state, "one@example.test", "Ada One", Group::Depositor, &["0801d"]).await;
        let second = a_user(state, "two@example.test", "Bo Two", Group::Depositor, &["0801d"]).await;
        let first_session = a_session(state, first.id).await;
        let second_session = a_session(state, second.id).await;
        (first, first_session, second, second_session)
    }

    /// The baseline the form currently renders, as a body would post it.
    async fn baseline_of(state: &EditorState, shortcode: &str) -> String {
        let record = DraftRepository::find(&*state.editor, shortcode)
            .await
            .unwrap()
            .expect("a draft to take a baseline from");
        urlencoding(&record.updated_at.to_rfc3339())
    }

    #[test]
    fn only_a_deadline_within_the_warning_window_reaches_a_reader() {
        // The filter itself, which the view cannot test: a rendering is handed
        // the deadline already filtered, so a test that injects one proves the
        // markup and not the threshold. Removing the filter passed both of
        // those, which is what this closes.
        let now = Utc::now();
        assert!(nearly_signed_out(now + chrono::Duration::minutes(29)).is_some());
        assert!(nearly_signed_out(now + chrono::Duration::minutes(31)).is_none());
        // A session that has just run out still warrants saying so, rather than
        // going quiet at the moment it matters most.
        assert!(nearly_signed_out(now - chrono::Duration::minutes(1)).is_some());
    }

    #[tokio::test]
    async fn a_fresh_session_is_not_warned_about_signing_out() {
        // The default session is twelve hours absolute and two hours idle, so
        // an ordinary form must be quiet. A warning permanently on screen is a
        // warning nobody reads.
        let (state, _) = test_state("section-no-warning").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!body.contains("about to end"), "{body}");
    }

    #[tokio::test]
    async fn an_autosave_carries_no_intent_and_is_treated_as_a_save() {
        // What the autosave trigger actually posts: the form body with no
        // submitter, so no `intent` at all. The handler reads an unknown or
        // absent verb as `save` — the recoverable branch, deliberately — so an
        // autosave can never submit or withdraw.
        let (state, _) = test_state("section-autosave").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "name=Typed+then+left+the+field"), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "the enhanced path patches the region");

        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(draft.payload.contains("Typed then left the field"), "{}", draft.payload);
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "an autosave must never submit"
        );
    }

    #[tokio::test]
    async fn a_save_over_a_draft_that_changed_underneath_is_refused_and_names_who() {
        // Two members of one project team, both with the form open. Without
        // this the second save silently replaces the first person's work.
        let (state, _) = test_state("section-concurrent").await;
        let (_first, first_session, _second, second_session) = two_project_mates(&state).await;
        let app = test_app(&state);

        // Ada saves, so a draft exists; Bo's form was rendered from it.
        as_session(&app, enhanced(OVERVIEW, "name=Ada+was+here"), &first_session).await;
        let bo_baseline = baseline_of(&state, "0801d").await;

        // Ada saves again, moving the draft under Bo's open form.
        as_session(&app, enhanced(OVERVIEW, "name=Ada+again"), &first_session).await;

        let response = as_session(
            &app,
            enhanced(OVERVIEW, &format!("name=Bo+was+here&baseline={bo_baseline}")),
            &second_session,
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "a refusal re-renders rather than redirecting"
        );
        let body = body_string(response).await;
        assert!(body.contains("changed while you were editing"), "{body}");
        assert!(body.contains("Ada One"), "the other editor is named: {body}");
        // What was typed comes back, so nothing has to be retyped.
        assert!(body.contains("Bo was here"), "the typed value survives: {body}");

        let stored = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(
            stored.payload.contains("Ada again"),
            "nothing was overwritten: {}",
            stored.payload
        );
        assert!(!stored.payload.contains("Bo was here"), "{}", stored.payload);
    }

    #[tokio::test]
    async fn saving_again_after_the_warning_keeps_this_depositors_version() {
        // Refused once, not for ever: the re-render carries a refreshed baseline, so a depositor
        // who decides to keep their version can. The row is still last-write-wins; what
        // this adds is that the overwrite is visible.
        let (state, _) = test_state("section-concurrent-again").await;
        let (_first, first_session, _second, second_session) = two_project_mates(&state).await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "name=Ada+was+here"), &first_session).await;
        let stale = baseline_of(&state, "0801d").await;
        as_session(&app, enhanced(OVERVIEW, "name=Ada+again"), &first_session).await;

        // Refused once.
        as_session(
            &app,
            enhanced(OVERVIEW, &format!("name=Bo+was+here&baseline={stale}")),
            &second_session,
        )
        .await;

        // Saving again, with the baseline the refusal re-rendered.
        let fresh = baseline_of(&state, "0801d").await;
        let response = as_session(
            &app,
            enhanced(OVERVIEW, &format!("name=Bo+was+here&baseline={fresh}")),
            &second_session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "the second save is accepted");
        let stored = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(stored.payload.contains("Bo was here"), "{}", stored.payload);
    }

    #[tokio::test]
    async fn a_body_with_no_baseline_is_saved_without_complaint() {
        // Deliberate: a body with no baseline was not posted from a form this
        // service rendered, so there is no revision it could have been looking
        // at and refusing it would protect nothing. It is also what keeps every
        // other test in this file — none of which posts one — testing the save
        // path rather than this check.
        let (state, _) = test_state("section-no-baseline").await;
        let (_first, first_session, _second, second_session) = two_project_mates(&state).await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "name=Ada+was+here"), &first_session).await;
        let response = as_session(&app, enhanced(OVERVIEW, "name=Bo+was+here"), &second_session).await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_form_names_the_other_editor_but_not_the_reader_themselves() {
        // "Saved by you" is the ordinary case and reads as noise, which is also
        // why the name is only looked up when it is somebody else.
        let (state, _) = test_state("section-last-editor").await;
        let (_first, first_session, _second, second_session) = two_project_mates(&state).await;
        let app = test_app(&state);
        as_session(&app, enhanced(OVERVIEW, "name=Ada+was+here"), &first_session).await;

        let own = body_string(as_session(&app, get(OVERVIEW), &first_session).await).await;
        assert!(own.contains("Draft last saved"), "{own}");
        assert!(!own.contains("by Ada One"), "a reader is not told they are themselves: {own}");

        let mate = body_string(as_session(&app, get(OVERVIEW), &second_session).await).await;
        assert!(mate.contains("by Ada One"), "the other editor is named: {mate}");
    }

    #[tokio::test]
    async fn the_form_posts_the_revision_it_was_rendered_from() {
        // The mechanism, asserted at the markup: without the hidden field the
        // check above has nothing to compare and every concurrent save is
        // silent again.
        let (state, _) = test_state("section-baseline-rendered").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // No draft yet: nothing to have moved, so nothing to post.
        let blank = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!blank.contains(r#"name="baseline""#), "{blank}");

        a_changed_draft(&state, &app, &session).await;
        let opened = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(opened.contains(r#"name="baseline""#), "{opened}");
        let record = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(
            opened.contains(&record.updated_at.to_rfc3339()),
            "the stored revision, not a formatted time: {opened}"
        );
    }

    #[tokio::test]
    async fn discarding_asks_first_and_writes_nothing_until_confirmed() {
        // The draft is the only copy of whatever has not been submitted, and
        // the delete cannot be undone.
        let (state, _) = test_state("section-discard-confirm").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        let response = as_session(&app, enhanced(OVERVIEW, "intent=discard-confirm"), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "the confirmation re-renders");
        let body = body_string(response).await;
        assert!(body.contains("cannot be undone"), "{body}");
        assert!(body.contains("Yes, discard the draft"), "{body}");
        // Backing out has to write nothing, so it is a link and not a button
        // that would fall through to `save`.
        assert!(body.contains("Keep the draft"), "{body}");
        // A named group, focused on the safe choice: the enhanced path morphs the panel in, where
        // focus would otherwise stay on the control that asked.
        assert!(body.contains(r#"role="group" aria-labelledby="confirm-heading""#), "{body}");
        let keep = body.find(">Keep the draft</a>").expect("the keep link");
        let anchor = &body[body[..keep].rfind("<a ").expect("its anchor")..keep];
        assert!(anchor.contains("autofocus"), "{anchor}");
        assert!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap().is_some(),
            "asking must not delete"
        );
    }

    #[tokio::test]
    async fn discarding_removes_the_draft_and_leaves_the_published_project() {
        // The one thing in the service that removes a draft — reject and
        // withdraw both keep it — and it removes only the draft: the form
        // re-opens pre-filled from the published metadata.
        let (state, _) = test_state("section-discard").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        let response = as_session(&app, enhanced(OVERVIEW, "intent=discard"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap(),
            None,
            "the draft is gone"
        );

        // The form still works and shows the published name, not the discarded
        // draft's title.
        let reopened = as_session(&app, get(OVERVIEW), &session).await;
        assert_eq!(reopened.status(), StatusCode::OK);
        let body = body_string(reopened).await;
        assert!(body.contains("Basler Edition der Bernoulli-Briefwechsel"), "{body}");
        assert!(!body.contains("A New Title"), "the discarded value is gone: {body}");
        assert!(body.contains("Nothing saved yet"), "{body}");
    }

    #[tokio::test]
    async fn the_enhanced_path_re_renders_a_discard_without_the_control_it_just_used() {
        // `phase_changed` re-resolves the request rather than patching two
        // fields of the old context, and this is the case that needs it: after
        // the draft is gone there is nothing to discard, so a region rendered
        // from the pre-delete context would still offer the control and still
        // claim a last-saved time.
        let (state, _) = test_state("section-discard-enhanced").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_round(&state, user.id, ReviewOutcome::Rejected, "Out of scope.").await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;

        let response = as_session(&app, enhanced(OVERVIEW, "intent=discard"), &session).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "the enhanced path patches rather than redirecting"
        );
        let body = body_string(response).await;
        assert!(!body.starts_with("<!DOCTYPE html>"), "a region, not a document: {body}");
        assert!(has_box(&body, "Draft discarded"), "{body}");
        assert!(
            !has_box(&body, "RDU rejected this submission"),
            "the flash stands alone: {body}"
        );
        assert!(!body.contains("Discard draft"), "the control is gone with the draft: {body}");
        assert!(body.contains("Nothing saved yet"), "{body}");
        assert_eq!(DraftRepository::find(&*state.editor, "0801d").await.unwrap(), None);
    }

    #[tokio::test]
    async fn discarding_a_project_with_no_draft_is_refused_and_the_control_is_not_offered() {
        // Nothing to discard: the form is already showing published metadata.
        let (state, _) = test_state("section-discard-none").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let opened = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!opened.contains("Discard draft"), "no draft, no control: {opened}");

        let response = as_session(&app, enhanced(OVERVIEW, "intent=discard"), &session).await;
        let body = body_string(response).await;
        assert!(body.contains("no draft to discard"), "{body}");
    }

    #[tokio::test]
    async fn discarding_a_draft_under_review_is_refused() {
        // The draft is what the depositor comes back to when RDU returns the
        // project, so it must not vanish from under a live review, and the
        // refusal says what to do instead.
        let (state, _) = test_state("section-discard-locked").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        a_changed_draft(&state, &app, &session).await;
        a_submission(&state, "0801d", user.id, SubmissionState::Submitted).await;

        let opened = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!opened.contains("Discard draft"), "locked, so no control: {opened}");

        let response = as_session(&app, enhanced(OVERVIEW, "intent=discard"), &session).await;
        let body = body_string(response).await;
        assert!(body.contains("cannot be discarded"), "{body}");
        assert!(body.contains("Take the submission back first"), "the way out is named: {body}");
        assert!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap().is_some(),
            "the draft survives"
        );
    }

    #[tokio::test]
    async fn a_depositor_cannot_discard_a_draft_on_a_project_they_are_not_assigned() {
        // The same gate every write here goes through: `context()` resolves
        // shape, then authorization, before anything reads state.
        let (state, _) = test_state("section-discard-forbidden").await;
        let owner = a_user(&state, "own@example.test", "An Owner", Group::Depositor, &["0801d"]).await;
        let app = test_app(&state);
        let owner_session = a_session(&state, owner.id).await;
        a_changed_draft(&state, &app, &owner_session).await;

        let outsider = a_user(&state, "out@example.test", "An Outsider", Group::Depositor, &["0803"]).await;
        let session = a_session(&state, outsider.id).await;
        let response = as_session(&app, enhanced(OVERVIEW, "intent=discard"), &session).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap().is_some(),
            "the draft survives"
        );
    }

    #[tokio::test]
    async fn withdrawing_asks_first() {
        // A withdrawal cannot be undone by the depositor: the submission's
        // place in the queue and whatever a reviewer recorded on it both go.
        let (state, _) = test_state("section-withdraw-confirm").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let submission = a_submission(&state, "0801d", user.id, SubmissionState::Submitted).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, enhanced(OVERVIEW, "intent=withdraw-confirm"), &session).await).await;
        assert!(body.contains("Yes, take it back"), "{body}");

        assert_eq!(
            SubmissionRepository::find(&*state.editor, submission)
                .await
                .unwrap()
                .map(|s| s.id),
            Some(submission),
            "asking must not withdraw"
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn declining_a_withdrawal_writes_nothing_and_says_nothing_was_refused() {
        // Backing out of an irreversible action has to be inert. As a button
        // with no intent it fell through to `save`, which this form refuses
        // while a submission is pending — so declining a withdrawal answered
        // "This project is in review ... Nothing was saved", the opposite of
        // the reassurance the control is for.
        let (state, _) = test_state("section-withdraw-decline").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let submission = a_submission(&state, "0801d", user.id, SubmissionState::Submitted).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, enhanced(OVERVIEW, "intent=withdraw-confirm"), &session).await).await;
        assert!(body.contains("Yes, take it back"), "the premise: the prompt is showing");
        // An anchor, not a submit. Asserted on the element and not on the href,
        // which the form's own `action` already carries either way.
        assert!(body.contains(">Keep waiting</a>"), "{body}");
        assert!(!body.contains(">Keep waiting</button>"), "{body}");
        assert!(body.contains(r#"role="group" aria-labelledby="confirm-heading""#), "{body}");
        let keep = body.find(">Keep waiting</a>").expect("the keep link");
        let anchor = &body[body[..keep].rfind("<a ").expect("its anchor")..keep];
        assert!(anchor.contains("autofocus"), "the safe choice takes focus: {anchor}");

        // What the button shape would have posted, and what it would have got:
        // the form is read-only while a submission is pending, so backing out
        // of a withdrawal answered a refusal.
        let as_a_button = body_string(as_session(&app, enhanced(OVERVIEW, ""), &session).await).await;
        assert!(as_a_button.contains("Nothing was saved"), "{as_a_button}");

        assert!(
            SubmissionRepository::find(&*state.editor, submission).await.unwrap().is_some(),
            "the submission is untouched throughout"
        );
    }

    #[tokio::test]
    async fn withdrawing_a_submission_that_is_no_longer_pending_is_reported() {
        // The terminal-state guard, at the surface a depositor reaches it
        // through: RDU finished the review while this page was open.
        let (state, _) = test_state("section-withdraw-gone").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            body_string(response).await.contains("no submission to take back"),
            "the reason is stated"
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn an_approved_submission_cannot_be_taken_back() {
        // The terminal-state rule from the depositor's side: an approved record
        // is on its way to a pull request and is no longer theirs to take back.
        // Allowed, it is the failure from the other direction — the PR open,
        // the editor record gone, and the project silently back at its published
        // state.
        let (state, _) = test_state("section-withdraw-approved").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let submission = a_submission(&state, "0801d", user.id, SubmissionState::Approved).await;
        let app = test_app(&state);

        // Not offered.
        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!body.contains("Take the submission back"), "{body}");

        // And refused when posted anyway.
        let response = as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body_string(response).await.contains("no submission to take back"));
        assert!(
            SubmissionRepository::find(&*state.editor, submission).await.unwrap().is_some(),
            "the approved record survives"
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_project_mate_may_withdraw_the_submission_somebody_else_made() {
        // "Their own" submission reads as the project's, which is how the rest
        // of the service scopes access: one draft per project, and a
        // project-mate can already overwrite the draft the submission was made
        // from. Scoped to the submitter, a submission would be unwithdrawable
        // whenever that account is away, or removed, which leaves
        // `submitted_by` naming nobody.
        let (state, _) = test_state("section-withdraw-mate").await;
        let author = a_user(&state, "a@example.test", "First Depositor", Group::Depositor, &["0801d"]).await;
        let mate = a_user(&state, "b@example.test", "Second Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, mate.id).await;
        a_submission(&state, "0801d", author.id, SubmissionState::Submitted).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);

        let rounds = ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap();
        assert_eq!(
            rounds[0].actor,
            Some(mate.id),
            "the round names who withdrew, not who submitted"
        );
    }

    #[tokio::test]
    async fn a_depositor_cannot_withdraw_a_submission_on_a_project_they_are_not_assigned() {
        // The project-scoped rule is `may_reach`, which `context` applies
        // before anything reads state — so this is a 403 rather than a refusal
        // message, like every other write here.
        let (state, _) = test_state("section-withdraw-unassigned").await;
        let owner = a_user(&state, "a@example.test", "Assigned", Group::Depositor, &["0801d"]).await;
        let outsider = a_user(&state, "b@example.test", "Unassigned", Group::Depositor, &["0803"]).await;
        let session = a_session(&state, outsider.id).await;
        a_submission(&state, "0801d", owner.id, SubmissionState::Submitted).await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;

        assert!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_some(),
            "the submission survives"
        );
    }

    /// Return the project to the depositor with `field` accepted, as
    /// request-changes will.
    async fn returned_with_accepted(state: &EditorState, user: Uuid, field: &str) {
        let submission = Submission {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            payload: "{}".to_string(),
            state: SubmissionState::InReview,
            submitted_by: Some(user),
            submitted_at: Utc::now(),
            reviewed_by: Some(user),
            reviewed_at: Some(Utc::now()),
            reviewer_note: None,
            review_state: Some(format!(r#"{{"{field}":{{"decision":"accept"}}}}"#)),
        };
        SubmissionRepository::create(&*state.editor, &submission).await.unwrap();
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: submission.shortcode.clone(),
            submission_id: submission.id,
            outcome: ReviewOutcome::ChangesRequested,
            note: Some("Please add a German description.".to_string()),
            review_state: submission.review_state.clone(),
            submitted_payload: Some(submission.payload.clone()),
            actor: Some(user),
            at: Utc::now(),
        };
        let applied = ReviewRoundRepository::request_changes(
            &*state.editor,
            submission.id,
            &DraftRecord {
                shortcode: submission.shortcode.clone(),
                payload: serde_json::to_string(&ProjectDraft::from_raw(state.published.get("0801d").expect("0801d")))
                    .unwrap(),
                updated_by: Some(user),
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
            &round,
        )
        .await
        .unwrap();
        assert_eq!(applied, Transition::Applied, "the fixture's return should be recorded");
    }

    /// Return the project to the depositor with `review_state` recorded, over the published
    /// project as the submission, as request-changes does: the draft handed back is
    /// `review::returned` over it. `recorded` false stands for a round from before its submitted
    /// payload was recorded.
    async fn returned_with(state: &EditorState, user: Uuid, review_state: &str, recorded: bool) {
        let submitted = ProjectDraft::from_raw(state.published.get("0801d").expect("0801d"));
        let payload = serde_json::to_string(&submitted).unwrap();
        let (decisions, error) = ReviewState::parse(Some(review_state));
        assert!(error.is_none(), "{error:?}");
        let handed_back = editor_core::review::returned(&submitted, &decisions);
        let submission = Submission {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            payload: payload.clone(),
            state: SubmissionState::InReview,
            submitted_by: Some(user),
            submitted_at: Utc::now(),
            reviewed_by: Some(user),
            reviewed_at: Some(Utc::now()),
            reviewer_note: None,
            review_state: Some(review_state.to_string()),
        };
        SubmissionRepository::create(&*state.editor, &submission).await.unwrap();
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: submission.shortcode.clone(),
            submission_id: submission.id,
            outcome: ReviewOutcome::ChangesRequested,
            note: None,
            review_state: submission.review_state.clone(),
            submitted_payload: recorded.then_some(payload),
            actor: Some(user),
            at: Utc::now(),
        };
        let draft = DraftRecord {
            shortcode: submission.shortcode.clone(),
            payload: serde_json::to_string(&handed_back).unwrap(),
            updated_by: Some(user),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let applied = ReviewRoundRepository::request_changes(&*state.editor, submission.id, &draft, &round)
            .await
            .unwrap();
        assert_eq!(applied, Transition::Applied, "the fixture's return should be recorded");
    }

    /// The `aria-label` of the rail link to `section`.
    fn rail_label<'a>(body: &'a str, section: &str) -> &'a str {
        let link = body
            .find(&format!(r#"href="/editor/projects/0801d/sections/{section}""#))
            .unwrap_or_else(|| panic!("no rail link to {section}: {body}"));
        let tag = &body[link..link + body[link..].find('>').expect("a tag end")];
        tag.split_once(r#"aria-label=""#)
            .map_or("", |(_, rest)| rest.split('"').next().unwrap_or_default())
    }

    #[tokio::test]
    async fn the_rail_marks_a_section_with_a_field_to_fix_until_it_is_changed() {
        let (state, _) = test_state("section-rail-to-fix").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with(
            &state,
            user.id,
            r#"{"name":{"decision":"needs_change","note":"Use the official name."}}"#,
            true,
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(DATASET), &session).await).await;
        assert!(rail_label(&body, "overview").ends_with(", 1 field to fix"), "{body}");
        assert!(!rail_label(&body, "dataset").contains("to fix"), "{body}");

        let region = body_string(as_session(&app, enhanced(OVERVIEW, "name=The+official+name"), &session).await).await;
        assert!(!rail_label(&region, "overview").contains("to fix"), "{region}");
    }

    /// The round box's "Fields to fix" list, from its heading to the list's end.
    fn fields_to_fix_list(body: &str) -> &str {
        let at = body
            .find(r#"id="round-fields-to-fix""#)
            .unwrap_or_else(|| panic!("no Fields to fix list: {body}"));
        &body[at..at + body[at..].find("</ul>").expect("a closed list")]
    }

    #[tokio::test]
    async fn the_round_box_lists_the_fields_to_fix_as_links_marked_once_changed() {
        // A round carried by field notes alone stores no general note: the list is what the box
        // then says.
        let (state, _) = test_state("section-fields-to-fix").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let decisions = r#"{
            "name": {"decision": "needs_change", "note": "Use the official name."},
            "legalInfo": {"decision": "needs_change", "note": "RDU only."},
            "keywords": {"decision": "accept"}
        }"#;
        returned_with(&state, user.id, decisions, true).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(DATASET), &session).await).await;
        assert!(has_box(&body, "RDU asked for changes"), "{body}");
        assert!(!body.contains("What RDU wrote"), "{body}");
        let list = fields_to_fix_list(&body);
        assert!(
            list.contains(r#"<a href="/editor/projects/0801d/sections/overview#name""#),
            "{list}"
        );
        assert!(
            list.contains(r#"<span class="font-bold">Legal info</span>"#),
            "a field this reader has no control for: {list}"
        );
        assert!(!list.contains("Keywords") && !list.contains("Changed"), "{list}");

        let region = body_string(as_session(&app, enhanced(OVERVIEW, "name=The+official+name"), &session).await).await;
        let list = fields_to_fix_list(&region);
        assert!(
            list.contains(r##"<a href="#name""##),
            "a link on the same page is its fragment: {list}"
        );
        assert!(list.contains(">Changed</span>"), "{list}");
    }

    #[tokio::test]
    async fn the_round_box_shows_the_depositors_value_beside_rdus() {
        let (state, _) = test_state("section-own-value").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let published = state.published.get("0801d").expect("0801d").name.clone();
        returned_with(
            &state,
            user.id,
            r#"{"name":{"decision":"accept","value":"Named by RDU"}}"#,
            true,
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        let box_at = body.find("Values RDU changed before deciding").expect("the substitutions list");
        let listed = &body[box_at..box_at + body[box_at..].find("</ul>").expect("a closed list")];
        assert!(listed.contains("RDU&#39;s value") || listed.contains("RDU's value"), "{listed}");
        assert!(listed.contains("Named by RDU"), "{listed}");
        assert!(listed.contains("Your value") && listed.contains(&published), "{listed}");
        assert!(body.contains("Changed by RDU."), "the accepted field says so: {body}");
    }

    /// No field label, no accepted-field lock and no rail mark: the page of a draft no round
    /// is being answered on.
    fn assert_unlabelled(body: &str) {
        assert!(!body.contains("Please fix") && !body.contains("-review\""), "{body}");
        assert!(
            !body.contains(">Accepted</span>") && !body.contains("RDU accepted this value"),
            "{body}"
        );
        assert!(
            body.contains(r#"name="officialName""#),
            "the accepted field is editable again: {body}"
        );
        assert!(!body.contains("to fix"), "{body}");
    }

    const SENT_BACK_AND_ACCEPTED: &str = r#"{
        "name": {"decision": "needs_change", "note": "Use the official name."},
        "officialName": {"decision": "accept"}
    }"#;

    #[tokio::test]
    async fn a_resubmission_withdrawn_again_shows_no_labels_and_no_lock() {
        let (state, _) = test_state("section-resubmit-withdraw").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with(&state, user.id, SENT_BACK_AND_ACCEPTED, true).await;
        let app = test_app(&state);
        let returned = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(
            returned.contains(">Please fix</span>") && returned.contains(">Accepted</span>"),
            "{returned}"
        );

        let sent =
            body_string(as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await).await;
        assert!(sent.contains("Sent to RDU"), "{sent}");
        as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;

        assert_unlabelled(&body_string(as_session(&app, get(OVERVIEW), &session).await).await);
    }

    #[tokio::test]
    async fn the_draft_after_an_approved_resubmission_shows_no_labels() {
        let (state, _) = test_state("section-resubmit-approve").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with(&state, user.id, SENT_BACK_AND_ACCEPTED, true).await;
        let app = test_app(&state);
        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=submit"), &session).await;
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the resubmission");
        assert!(submission.review_state.is_some(), "the resubmission carries the Accept over");
        let record = editor_core::records::ApprovedRecord {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            payload: submission.payload.clone(),
            approved_by: Some(user.id),
            approved_at: Utc::now(),
        };
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            submission_id: submission.id,
            outcome: ReviewOutcome::Approved,
            note: None,
            review_state: submission.review_state.clone(),
            submitted_payload: Some(submission.payload.clone()),
            actor: Some(user.id),
            at: Utc::now(),
        };
        let applied = ReviewRoundRepository::approve(&*state.editor, submission.id, &record, &round)
            .await
            .unwrap();
        assert_eq!(applied, Transition::Applied);

        assert_unlabelled(&body_string(as_session(&app, get(OVERVIEW), &session).await).await);
    }

    #[tokio::test]
    async fn a_round_without_its_payload_shows_decisions_and_rdus_values_only() {
        let (state, _) = test_state("section-unrecorded-round").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let decisions = r#"{
            "name": {"decision": "accept", "value": "Named by RDU"},
            "shortDescription": {"decision": "needs_change", "note": "Shorter, please."}
        }"#;
        returned_with(&state, user.id, decisions, false).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, enhanced(OVERVIEW, "shortDescription=Edited"), &session).await).await;
        assert!(body.contains(">Accepted</span>"), "{body}");
        assert!(
            body.contains(">Please fix</span>") && body.contains("Shorter, please."),
            "{body}"
        );
        assert!(
            body.contains("Values RDU changed before deciding") && body.contains("Named by RDU"),
            "{body}"
        );
        assert!(!body.contains("Your value") && !body.contains("RDU&#39;s value"), "{body}");
        assert!(!body.contains(">Changed</span>") && !body.contains("Changed by RDU"), "{body}");
    }

    #[tokio::test]
    async fn a_locked_returned_draft_shows_no_rail_mark_and_no_field_labels() {
        let (state, _) = test_state("section-rail-locked").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with(
            &state,
            user.id,
            r#"{"name":{"decision":"needs_change","note":"Use the official name."}}"#,
            true,
        )
        .await;
        let pending = Submission {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            payload: "{}".to_string(),
            state: SubmissionState::Submitted,
            submitted_by: Some(user.id),
            submitted_at: Utc::now(),
            reviewed_by: None,
            reviewed_at: None,
            reviewer_note: None,
            review_state: None,
        };
        SubmissionRepository::create(&*state.editor, &pending).await.unwrap();
        let app = test_app(&state);

        let locked = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(!rail_label(&locked, "overview").contains("to fix"), "{locked}");
        assert!(
            !locked.contains("Please fix") && !locked.contains("Use the official name."),
            "{locked}"
        );
    }

    #[tokio::test]
    async fn an_accepted_field_is_not_written_by_a_save() {
        // Request-changes retains the per-field state, and nothing stopped the
        // depositor altering an accepted field — which then re-entered review
        // still flagged accepted. The gate is this applier skip: not rendering
        // the control stops an ordinary browser, and only this stops a
        // hand-built body.
        let (state, _) = test_state("section-accepted-lock").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with_accepted(&state, user.id, "name").await;
        let app = test_app(&state);
        let published = state.published.get("0801d").expect("0801d").name.clone();

        // `officialName` is not accepted, so the same post proves the skip is
        // per field rather than a whole-form lock in disguise.
        as_session(
            &app,
            enhanced(OVERVIEW, "name=Altered+behind+RDU&officialName=A+new+official+name"),
            &session,
        )
        .await;

        let draft: ProjectDraft = serde_json::from_str(
            &DraftRepository::find(&*state.editor, "0801d")
                .await
                .unwrap()
                .expect("a draft")
                .payload,
        )
        .unwrap();
        assert_eq!(
            draft.get("name").and_then(Value::as_str),
            Some(published.as_str()),
            "the accepted field is unchanged"
        );
        assert_eq!(
            draft.get("officialName").and_then(Value::as_str),
            Some("A new official name"),
            "an undecided field is still writable"
        );
    }

    #[tokio::test]
    async fn an_accepted_multilingual_field_cannot_be_written_through_its_language_keys() {
        // The plausible bypass: a multilingual field posts under `description.de`,
        // not under `description`, so a skip keyed on the field id looks like it
        // would miss it. It does not — `apply` derives every body key it reads
        // from the `field` argument, and the skip means `apply` is never called
        // for that field at all. Worth pinning rather than reasoning about,
        // because the two names genuinely differ.
        let (state, _) = test_state("section-accepted-multilingual").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with_accepted(&state, user.id, "description").await;
        let app = test_app(&state);
        let published = ProjectDraft::from_raw(state.published.get("0801d").expect("0801d"));

        as_session(
            &app,
            enhanced(OVERVIEW, "description.de=Altered+behind+RDU&description.en=And+this+too"),
            &session,
        )
        .await;

        let draft: ProjectDraft = serde_json::from_str(
            &DraftRepository::find(&*state.editor, "0801d")
                .await
                .unwrap()
                .expect("a draft")
                .payload,
        )
        .unwrap();
        assert_eq!(
            draft.get("description"),
            published.get("description"),
            "no language key of an accepted field was written"
        );
    }

    #[tokio::test]
    async fn an_accepted_field_renders_as_a_value_with_its_reason() {
        // A whole-form lock and an accepted field are both read-only and lift
        // on different events, so the reader has to be told which applies.
        let (state, _) = test_state("section-accepted-render").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with_accepted(&state, user.id, "name").await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;

        assert!(body.contains("RDU accepted this value"), "{body}");
        assert!(!body.contains(r#"name="name""#), "the accepted field posts nothing: {body}");
        assert!(
            body.contains(r#"name="officialName""#),
            "an undecided field still has a control"
        );
    }

    #[tokio::test]
    async fn the_lock_applies_only_while_the_latest_round_asked_for_changes() {
        // A rejected or withdrawn round's decisions are moot: the submission
        // they were recorded against is gone, so nothing is being answered and
        // locking a field would fix a value nobody accepted for this round.
        let (state, _) = test_state("section-accepted-only-returned").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        returned_with_accepted(&state, user.id, "name").await;
        // A later round that discards, on top of the one that returned.
        let submission = a_submission(&state, "0801d", user.id, SubmissionState::InReview).await;
        ReviewRoundRepository::discard(
            &*state.editor,
            submission,
            &ReviewRound {
                id: Uuid::new_v4(),
                shortcode: "0801d".to_string(),
                submission_id: submission,
                outcome: ReviewOutcome::Rejected,
                note: Some("Not this time.".to_string()),
                // Accepting `name` here too: with an empty snapshot the
                // assertion below would hold whatever the outcome filter did,
                // so the test would pass against no filter at all.
                review_state: Some(r#"{"name":{"decision":"accept"}}"#.to_string()),
                submitted_payload: None,
                actor: Some(user.id),
                at: Utc::now() + chrono::Duration::seconds(1),
            },
        )
        .await
        .unwrap();
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "name=Editable+again"), &session).await;

        let draft: ProjectDraft = serde_json::from_str(
            &DraftRepository::find(&*state.editor, "0801d")
                .await
                .unwrap()
                .expect("a draft")
                .payload,
        )
        .unwrap();
        assert_eq!(draft.get("name").and_then(Value::as_str), Some("Editable again"));
    }

    /// As the depositor, submit `0801d` with Name and Short description changed; as RDU, accept
    /// Name and send Short description back with a note. Returns the depositor's session.
    async fn returned_with_name_accepted(state: &TestState, app: &axum::Router) -> String {
        let depositor = a_user(state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(state, depositor.id).await;
        let rdu = a_user(state, "rdu@example.test", "An RDU Member", Group::Rdu, &[]).await;
        let rdu_session = a_session(state, rdu.id).await;
        let submitted = as_session(
            app,
            enhanced(OVERVIEW, "name=A+New+Title&shortDescription=A+first+try&intent=submit"),
            &session,
        )
        .await;
        assert_eq!(submitted.status(), StatusCode::OK);
        let returned = format!(
            "intent={}&{}=1&decision.name=accept&decision.shortDescription=needs_change&field-note.\
             shortDescription=Say+what+it+is",
            crate::pages::review::REQUEST_CHANGES,
            crate::pages::review::CONFIRMED,
        );
        as_session(app, enhanced("/editor/review/0801d", &returned), &rdu_session).await;
        assert!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_none(),
            "the fixture's request for changes should end the round"
        );
        session
    }

    async fn pending_review_state(state: &TestState) -> ReviewState {
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        let (review_state, error) = ReviewState::parse(submission.review_state.as_deref());
        assert!(error.is_none(), "{error:?}");
        review_state
    }

    #[tokio::test]
    async fn a_resubmission_starts_with_the_accepts_of_the_round_it_answers() {
        let (state, _) = test_state("section-carry-over").await;
        let app = test_app(&state);
        let session = returned_with_name_accepted(&state, &app).await;

        as_session(&app, enhanced(OVERVIEW, "shortDescription=Fixed&intent=submit"), &session).await;

        let carried = pending_review_state(&state).await;
        assert_eq!(carried.accepted_fields(), ["name"]);
        assert_eq!(
            carried.decision("shortDescription"),
            None,
            "the field sent back needs review again"
        );
    }

    #[tokio::test]
    async fn a_withdrawal_between_two_resubmissions_does_not_reset_the_carried_accepts() {
        let (state, _) = test_state("section-carry-over-withdrawn").await;
        let app = test_app(&state);
        let session = returned_with_name_accepted(&state, &app).await;
        as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;
        as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;
        assert!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_none(),
            "the premise: the first resubmission was withdrawn"
        );

        as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;

        assert_eq!(pending_review_state(&state).await.accepted_fields(), ["name"]);
    }

    #[tokio::test]
    async fn an_accept_rdu_changed_on_a_withdrawn_resubmission_does_not_carry_over() {
        let (state, _) = test_state("section-carry-over-overruled").await;
        let app = test_app(&state);
        let session = returned_with_name_accepted(&state, &app).await;
        as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;
        assert_eq!(
            pending_review_state(&state).await.accepted_fields(),
            ["name"],
            "the premise: the resubmission carried the Accept"
        );
        let rdu = a_user(&state, "rdu2@example.test", "Another RDU Member", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        as_session(
            &app,
            enhanced("/editor/review/0801d", "decision.name=needs_change"),
            &rdu_session,
        )
        .await;
        assert_eq!(pending_review_state(&state).await.decision("name"), Some(Decision::NeedsChange));
        as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;

        as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;

        assert!(pending_review_state(&state).await.accepted_fields().is_empty());
    }

    #[tokio::test]
    async fn an_accepted_field_edited_after_a_withdrawal_does_not_carry_over() {
        // The lock is lifted once the newest round is a withdrawal, and carry-over looks past it:
        // only the equality check stops the edited value arriving accepted.
        let (state, _) = test_state("section-carry-over-edited").await;
        let app = test_app(&state);
        let session = returned_with_name_accepted(&state, &app).await;
        as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;
        as_session(&app, enhanced(OVERVIEW, "intent=withdraw"), &session).await;

        as_session(
            &app,
            enhanced(OVERVIEW, "name=Edited+after+withdrawing&intent=submit"),
            &session,
        )
        .await;

        assert!(pending_review_state(&state).await.accepted_fields().is_empty());
    }

    #[tokio::test]
    async fn an_unreadable_previous_round_carries_nothing_and_the_submit_still_succeeds() {
        let (state, _) = test_state("section-carry-over-unreadable").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let submission = a_submission(&state, "0801d", user.id, SubmissionState::InReview).await;
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: "0801d".to_string(),
            submission_id: submission,
            outcome: ReviewOutcome::ChangesRequested,
            note: Some("Please add a German description.".to_string()),
            review_state: Some(r#"{"name":{"decision":"accept"}}"#.to_string()),
            submitted_payload: Some("{".to_string()),
            actor: Some(user.id),
            at: Utc::now(),
        };
        let draft = DraftRecord {
            shortcode: "0801d".to_string(),
            payload: serde_json::to_string(&ProjectDraft::from_raw(state.published.get("0801d").expect("0801d")))
                .unwrap(),
            updated_by: Some(user.id),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        ReviewRoundRepository::request_changes(&*state.editor, submission, &draft, &round)
            .await
            .unwrap();
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "shortDescription=Fixed&intent=submit"), &session).await;

        assert_eq!(response.status(), StatusCode::OK);
        let submitted = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        assert_eq!(submitted.review_state, None);
    }

    #[tokio::test]
    async fn an_unknown_intent_saves_rather_than_submitting_or_withdrawing() {
        // Submit and withdraw are not undoable by the depositor and a save is,
        // so a body naming a verb this build does not know has to take the
        // recoverable branch.
        let (state, _) = test_state("section-unknown-intent").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=approve"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);

        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the draft was saved");
        assert!(draft.payload.contains("A New Title"), "{}", draft.payload);
    }

    /// Put a pending submission in front of the project.
    async fn a_submission(state: &EditorState, shortcode: &str, user: Uuid, submission_state: SubmissionState) -> Uuid {
        let submission = Submission {
            id: Uuid::new_v4(),
            shortcode: shortcode.to_string(),
            payload: "{}".to_string(),
            state: submission_state,
            submitted_by: Some(user),
            submitted_at: Utc::now(),
            reviewed_by: None,
            reviewed_at: None,
            reviewer_note: None,
            review_state: None,
        };
        SubmissionRepository::create(&*state.editor, &submission)
            .await
            .expect("the submission should store");
        submission.id
    }

    #[tokio::test]
    async fn a_project_in_review_is_read_only_and_a_save_against_it_is_refused() {
        for submission_state in [SubmissionState::Submitted, SubmissionState::InReview] {
            let label = format!("section-locked-{submission_state}");
            let db = open_test_db(&label).await;
            let state = state_over(db.editor.clone());
            let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
            let session = a_session(&state, user.id).await;
            a_submission(&state, "0801d", user.id, submission_state).await;
            let app = test_app(&state);

            let read = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
            assert!(!read.contains("Save draft"), "{submission_state}: {read}");
            assert!(!read.contains(r#"name="name""#), "{submission_state}: {read}");

            // Re-checked at the write, not only at the render: the render is a
            // `GET`, so nothing stops a `POST` arriving without one — or
            // arriving after a reviewer picked the project up in the meantime.
            let refused = as_session(&app, enhanced(OVERVIEW, "name=Sneaked+In"), &session).await;
            assert_eq!(refused.status(), StatusCode::OK, "{submission_state}");
            let body = body_string(refused).await;
            assert!(body.contains("cannot be changed"), "{submission_state}: {body}");
            assert_eq!(
                db.editor.count_rows("drafts").await,
                0,
                "{submission_state}: nothing may be written"
            );
        }
    }

    #[tokio::test]
    async fn an_approved_submission_does_not_lock_the_form() {
        // An approved record is waiting for release and
        // is no longer the depositor's to wait on, so editing again starts the
        // next cycle rather than disturbing a review in progress.
        let (state, _) = test_state("section-approved").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_submission(&state, "0801d", user.id, SubmissionState::Approved).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
        assert!(body.contains("Save draft"), "{body}");
        let saved = as_session(&app, enhanced(OVERVIEW, "name=Next+Cycle"), &session).await;
        assert_eq!(saved.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn an_unpublished_project_opens_blank_without_reading_as_an_error() {
        // Absent from the published set is not "does not exist", and the published metadata
        // the form pre-fills from is then empty.
        let (state, _) = test_state("section-unpublished").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["9999"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, get("/editor/projects/9999/sections/overview"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains("nothing to pre-fill"), "{body}");
        assert!(body.contains("Save draft"), "{body}");
    }

    /// Every proposal stored for `shortcode`, for asserting on what a propose intent wrote.
    async fn proposals_for(state: &EditorState, shortcode: &str) -> Vec<EntityProposal> {
        EntityProposalRepository::list_for_shortcode(&*state.editor, shortcode)
            .await
            .expect("proposals should read")
    }

    /// The id a propose intent allocates `nth` (from 0) for `kind`: past the highest id the
    /// committed corpus holds. Read from the store rather than written out, so publishing a
    /// project, which grows the corpus, does not move the expected id under these tests.
    fn next_free(state: &EditorState, kind: ProposalKind, nth: u32) -> String {
        editor_core::proposals::format_entity_id(kind, state.agents.highest_id_number(kind) + 1 + nth)
    }

    #[tokio::test]
    async fn propose_person_allocates_against_the_committed_corpus_and_names_the_id() {
        let (state, _) = test_state("section-propose-person").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "intent=propose-person"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains(&next_free(&state, ProposalKind::Person, 0)), "{body}");

        let proposals = proposals_for(&state, "0801d").await;
        assert_eq!(proposals.len(), 1, "{proposals:?}");
        assert_eq!(proposals[0].entity_id, next_free(&state, ProposalKind::Person, 0));
        assert_eq!(proposals[0].kind, ProposalKind::Person);
        assert_eq!(proposals[0].operation, ProposalOperation::New);
        assert_eq!(proposals[0].status, ProposalStatus::Draft);
        assert_eq!(proposals[0].proposed_by, Some(user.id));
    }

    #[tokio::test]
    async fn propose_organization_allocates_against_the_committed_corpus() {
        let (state, _) = test_state("section-propose-organization").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "intent=propose-organization"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body_string(response)
            .await
            .contains(&next_free(&state, ProposalKind::Organization, 0)));

        let proposals = proposals_for(&state, "0801d").await;
        assert_eq!(proposals.len(), 1, "{proposals:?}");
        assert_eq!(proposals[0].entity_id, next_free(&state, ProposalKind::Organization, 0));
        assert_eq!(proposals[0].kind, ProposalKind::Organization);
    }

    #[tokio::test]
    async fn proposing_twice_allocates_two_different_ids() {
        let (state, _) = test_state("section-propose-twice").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "intent=propose-person"), &session).await;
        as_session(&app, enhanced(OVERVIEW, "intent=propose-person"), &session).await;

        let mut ids: Vec<String> = proposals_for(&state, "0801d").await.into_iter().map(|p| p.entity_id).collect();
        ids.sort();
        assert_eq!(
            ids,
            vec![
                next_free(&state, ProposalKind::Person, 0),
                next_free(&state, ProposalKind::Person, 1)
            ]
        );
    }

    #[tokio::test]
    async fn a_propose_intent_saves_the_posted_body_first() {
        // Same reasoning as submit's own comment: starting a proposal must not cost the depositor
        // whatever they had just typed.
        let (state, _) = test_state("section-propose-saves-first").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "name=A+New+Title&intent=propose-person"), &session).await;

        let draft = DraftRepository::find(&*state.editor, "0801d").await.unwrap().expect("a draft");
        assert!(draft.payload.contains("A New Title"), "{}", draft.payload);
    }

    #[tokio::test]
    async fn propose_changes_with_an_id_that_resolves_to_nobody_creates_nothing_and_refuses() {
        let (state, _) = test_state("section-propose-changes-unknown").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced(OVERVIEW, "intent=propose-changes:attributions:person-999"),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "a refusal, not a 500");
        assert!(
            body_string(response).await.contains("nothing was started"),
            "the reason is stated"
        );
        assert!(proposals_for(&state, "0801d").await.is_empty());
    }

    /// Driven through the **rendered markup** rather than a hand-built body.
    ///
    /// A section renders every one of its fields inside one `<form>`, so a project with two
    /// resolved agent references renders two "Propose changes" controls. Both a native submit and
    /// Datastar's form mode post every *field* regardless of which button was clicked, so an id in
    /// a hidden input arrives twice and `FormBody::get` takes the first — clicking the second
    /// row's button would propose a change to the first row's entity, silently. Only the activated
    /// **button** posts its name and value, which is why the id lives there.
    ///
    /// A hand-built body cannot catch this: it carries one `propose.entity` value, so the
    /// collision never exists in it.
    #[tokio::test]
    async fn propose_changes_targets_the_row_whose_button_was_clicked() {
        let (state, _) = test_state("section-propose-changes-second-row").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";

        // Two resolved contributors, saved through the form itself so the stored draft is exactly
        // what a depositor would have produced — and so the render below is the real markup.
        as_session(
            &app,
            enhanced(
                CONTRIBUTORS,
                "attributions.row=r0&attributions.r0.contributor=person-001&attributions.r0.role=Author\
                 &attributions.row=r1&attributions.r1.contributor=organization-008&attributions.r1.role=Funder",
            ),
            &session,
        )
        .await;

        let rendered = body_string(as_session(&app, get(CONTRIBUTORS), &session).await).await;
        assert!(
            rendered.contains(r#"value="propose-changes:attributions:person-001""#)
                && rendered.contains(r#"value="propose-changes:attributions:organization-008""#),
            "both rows must offer their own control: {rendered}"
        );
        // Neither row may put the id in a field every submit carries.
        assert!(!rendered.contains(r#"name="propose.entity""#), "{rendered}");

        // Click the **second** row's control, exactly as the markup posts it.
        as_session(
            &app,
            enhanced(CONTRIBUTORS, "intent=propose-changes:attributions:organization-008"),
            &session,
        )
        .await;

        let proposals = proposals_for(&state, "0801d").await;
        assert_eq!(proposals.len(), 1, "{proposals:?}");
        assert_eq!(
            proposals[0].entity_id, "organization-008",
            "the clicked row's entity, not whichever rendered first"
        );
    }

    #[tokio::test]
    async fn proposing_a_change_opens_its_entity_form_carrying_the_card_it_came_from() {
        let (state, _) = test_state("section-propose-changes-opens").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";
        const TARGET: &str = "/editor/projects/0801d/entities/organization-008?section=contributors&field=attributions";
        let intent = "intent=propose-changes:attributions:organization-008";

        // The second press opens the live proposal the first one started.
        for press in ["first", "second"] {
            let opened = as_session(&app, enhanced(CONTRIBUTORS, intent), &session).await;
            assert_eq!(opened.status(), StatusCode::OK, "{press}: Datastar processes only a 200");
            assert_eq!(
                opened.headers()["content-type"],
                "text/javascript",
                "{press}: run once, as a script"
            );
            assert_eq!(
                body_string(opened).await,
                format!("window.location.assign(\"{TARGET}\")"),
                "{press}"
            );
        }
        assert_eq!(proposals_for(&state, "0801d").await.len(), 1, "one proposal, opened twice");
    }

    #[tokio::test]
    async fn a_return_target_outside_the_registry_falls_back_to_the_project() {
        let (state, _) = test_state("section-propose-changes-bad-origin").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        as_session(
            &app,
            enhanced(OVERVIEW, "intent=propose-changes:attributions:organization-008"),
            &session,
        )
        .await;

        let page = |query: &str| format!("/editor/projects/0801d/entities/organization-008?{query}");
        let back = |rendered: &str| {
            let start = rendered.find("Back to the project").expect("the back link");
            rendered[..start]
                .rsplit("href=\"")
                .next()
                .map(|rest| rest.split('"').next().unwrap_or_default().to_string())
        };
        let valid =
            body_string(as_session(&app, get(&page("section=contributors&field=attributions")), &session).await).await;
        assert_eq!(
            back(&valid).as_deref(),
            Some("/editor/projects/0801d/sections/contributors#attributions-card-organization-008")
        );
        for query in [
            "section=%2F%2Fevil.example",
            "section=https://evil.example",
            "section=nope&field=attributions",
        ] {
            let rendered = body_string(as_session(&app, get(&page(query)), &session).await).await;
            assert_eq!(back(&rendered).as_deref(), Some("/editor/projects/0801d"), "{query}");
        }
    }

    #[tokio::test]
    async fn the_proposals_box_names_a_renamed_agent_by_its_proposed_name() {
        let (state, _) = test_state("section-proposals-box-proposed-name").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";
        const ID: &str = "organization-008";
        let old_name = state.agents.get(ID).expect("a published agent").label.clone();
        assert!(
            !old_name.is_empty() && old_name != ID,
            "the fixture agent must carry a name: {old_name:?}"
        );

        as_session(
            &app,
            enhanced(CONTRIBUTORS, &format!("intent=propose-changes:attributions:{ID}")),
            &session,
        )
        .await;
        let proposal = proposals_for(&state, "0801d").await.into_iter().next().expect("a proposal");
        let mut payload: Value = serde_json::from_str(&proposal.payload).expect("the seeded payload is JSON");
        payload["name"] = json!("Renamed By The Depositor");
        EntityProposalRepository::update_payload(&*state.editor, proposal.id, &payload.to_string(), Utc::now())
            .await
            .expect("the payload should update");

        let rendered = body_string(as_session(&app, get(CONTRIBUTORS), &session).await).await;

        let link = |name: &str| {
            maud::html! {
                (name)
                " (organisation)"
            }
            .into_string()
        };
        assert!(
            rendered.contains(&format!(">{}</a>", link("Renamed By The Depositor"))),
            "{rendered}"
        );
        assert!(!rendered.contains(&format!(">{}</a>", link(&old_name))), "{rendered}");
    }

    #[tokio::test]
    async fn a_change_proposal_is_seeded_with_the_whole_published_entity_minus_its_id() {
        // Accepting a change proposal writes its payload as the entity file, so an unseeded
        // payload is data loss: `organization-001` carries a four-member `address` that no
        // organisation form would have to render for the member to survive. This is the property
        // `ProjectDraft` gives a project, applied to an entity.
        let (state, _) = test_state("section-propose-changes-seeded").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(OVERVIEW, "intent=propose-changes:attributions:organization-001"),
            &session,
        )
        .await;

        let proposals = proposals_for(&state, "0801d").await;
        let payload: serde_json::Value =
            serde_json::from_str(&proposals[0].payload).expect("the seeded payload is JSON");
        assert_eq!(payload["name"], "Université de Lausanne");
        assert_eq!(payload["url"], "https://www.unil.ch/");
        assert_eq!(
            payload["address"]["locality"], "Lausanne",
            "a member no form has to render survives"
        );
        assert!(
            payload.get("id").is_none(),
            "the payload must not carry `id` — it lives in entity_id"
        );
        assert_eq!(proposals[0].entity_id, "organization-001");
    }

    /// A committed organisation with an already incomplete address, end to end.
    ///
    /// `organization-065` (Tanta University) is committed with no `postalCode`. A depositor
    /// proposing any other change to it must not be made to invent one — "all four members or
    /// omit `address`" applies to what they wrote, not to what they inherited. The same carve-out
    /// `typed_sentinels` already makes for a reference `url` because `0110_h-steiner` holds
    /// `MISSING`.
    ///
    /// It only passes once this layer hands `check_organization` the published entity to compare
    /// against; without that the carve-out is dead code.
    #[tokio::test]
    async fn a_change_to_an_organisation_with_an_already_incomplete_address_can_be_submitted() {
        let (state, _) = test_state("section-propose-changes-grandfathered").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(OVERVIEW, "intent=propose-changes:attributions:organization-065"),
            &session,
        )
        .await;

        let proposals = proposals_for(&state, "0801d").await;
        let payload: serde_json::Value = serde_json::from_str(&proposals[0].payload).expect("JSON");
        assert!(
            payload["address"]["postalCode"].as_str().unwrap_or_default().is_empty(),
            "the seed really is incomplete, or this test proves nothing: {payload}"
        );

        let response = as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(
            !body.contains("has not been finished"),
            "an inherited incomplete address must not refuse the submission: {body}"
        );
    }

    #[tokio::test]
    async fn a_propose_intent_against_a_locked_project_is_refused() {
        let (state, _) = test_state("section-propose-locked").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_submission(&state, "0801d", user.id, SubmissionState::InReview).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced(OVERVIEW, "intent=propose-person"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body_string(response).await.contains("in review"));
        assert!(proposals_for(&state, "0801d").await.is_empty());
    }

    #[tokio::test]
    async fn submit_is_refused_when_a_live_proposal_has_findings_and_names_it() {
        let (state, _) = test_state("section-submit-proposal-findings").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // Started with an empty payload, which is what `propose-person` always creates — nothing
        // has filled it in yet, so `check_person` has plenty to find.
        as_session(&app, enhanced(OVERVIEW, "intent=propose-person"), &session).await;

        let response = as_session(&app, enhanced(OVERVIEW, "intent=submit"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains("has not been finished"), "{body}");
        assert!(
            body.contains(&next_free(&state, ProposalKind::Person, 0)),
            "names the proposal: {body}"
        );
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "nothing was submitted"
        );
    }

    #[tokio::test]
    async fn submit_passes_once_the_proposals_payload_satisfies_its_checks() {
        let (state, _) = test_state("section-submit-proposal-satisfied").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        // Alongside a genuine change to the draft: the project otherwise equals what is published,
        // and submit's own "nothing to review" gate would refuse it for that reason instead —
        // proving nothing about the proposal gate this test is for.
        as_session(&app, enhanced(OVERVIEW, "name=Updated+Title&intent=propose-person"), &session).await;
        let proposal = proposals_for(&state, "0801d").await.into_iter().next().expect("the proposal");
        EntityProposalRepository::update_payload(
            &*state.editor,
            proposal.id,
            r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#,
            Utc::now(),
        )
        .await
        .unwrap();

        // A refusal answers 200 as well, so the flash is the first proof the proposal gate let
        // this through.
        let response = as_session(&app, enhanced(OVERVIEW, "name=Updated+Title&intent=submit"), &session).await;
        let body = body_string(response).await;
        assert!(body.contains("Sent to RDU"), "a refusal would carry its notice instead: {body}");
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .map(|submission| submission.state),
            Some(SubmissionState::Submitted)
        );
    }

    #[tokio::test]
    async fn a_just_allocated_id_resolves_in_the_picker_once_its_payload_is_filled_in() {
        // `payload: "{}"` is what `propose-person` always stores, and it does not deserialize into
        // a `Person` — so it cannot resolve yet, exactly like an entity form nobody has saved. This
        // fills it in directly through the repository, standing in for the entity form this chunk
        // does not build, and checks the plumbing this chunk does own: `AgentScope::with_proposals`
        // wired into the section context.
        let (state, _) = test_state("section-propose-resolves").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        as_session(&app, enhanced(OVERVIEW, "intent=propose-person"), &session).await;
        let proposal = proposals_for(&state, "0801d").await.into_iter().next().expect("the proposal");
        EntityProposalRepository::update_payload(
            &*state.editor,
            proposal.id,
            r#"{"givenNames":["Ada"],"familyNames":["Lovelace"],"jobTitles":[]}"#,
            Utc::now(),
        )
        .await
        .unwrap();

        // The summary panel renders only on a section holding an agent field, which "overview" is
        // not: `contactPoint`/`attributions` are "contributors".
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";
        let opened = body_string(as_session(&app, get(CONTRIBUTORS), &session).await).await;
        assert!(opened.contains(&proposal.entity_id), "the summary names it: {opened}");

        // And the picker's own search finds it by the name that payload gives it, which is what
        // a depositor has to type to reference it.
        let searched = body_string(
            as_session(
                &app,
                get(&format!("{CONTRIBUTORS}/agents?for=attributions.r0.contributor&q=Lovelace")),
                &session,
            )
            .await,
        )
        .await;
        assert!(
            searched.contains(&format!(r#"contributor:{}""#, proposal.entity_id)),
            "the search must offer the proposal it just allocated: {searched}"
        );

        // And a field naming it is no longer refused as unresolvable.
        as_session(
            &app,
            enhanced(
                CONTRIBUTORS,
                &format!("contactPoint.row=0&contactPoint.0={}", proposal.entity_id),
            ),
            &session,
        )
        .await;
        let refusal = as_session(&app, enhanced(CONTRIBUTORS, "intent=submit"), &session).await;
        assert!(
            !body_string(refusal)
                .await
                .contains("is not a person or organisation the repository knows"),
            "{} must resolve now that it has a name",
            proposal.entity_id
        );
    }

    #[tokio::test]
    async fn the_proposals_summary_lists_a_live_proposal_and_is_absent_with_none() {
        // The summary is gated on a section holding an agent field — "contributors"
        // (`contactPoint`/`attributions`), not "overview".
        const CONTRIBUTORS: &str = "/editor/projects/0801d/sections/contributors";
        let (state, _) = test_state("section-propose-summary").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let before = body_string(as_session(&app, get(CONTRIBUTORS), &session).await).await;
        assert!(
            !before.contains("Proposed persons and organisations"),
            "an empty panel reads as broken: {before}"
        );

        as_session(&app, enhanced(OVERVIEW, "intent=propose-organization"), &session).await;

        let after = body_string(as_session(&app, get(CONTRIBUTORS), &session).await).await;
        assert!(after.contains("Proposed persons and organisations"), "{after}");
        // At `h2`, not `h3`. This panel renders above the section form, whose own title is an
        // `h2`, under the page's single `h1` — as an `h3` the outline ran 1 -> 3 -> 2, so a reader
        // navigating by heading level got a broken tree and one jumping from the `h1` to the next
        // `h2` skipped the panel although it comes first in reading order.
        assert!(
            after.contains(r#"<h2 class="font-display text-base mb-2">Proposed persons and organisations</h2>"#),
            "the summary heading must be an h2: {after}"
        );
        assert!(after.contains(&next_free(&state, ProposalKind::Organization, 0)), "{after}");
        assert!(after.contains("Organisation"), "the kind is named: {after}");
    }

    /// The projects the end-to-end round-trip drives, and what each still proves.
    ///
    /// Chosen rather than sampled: a project with no trap would let this pass on
    /// the strength of the plumbing alone. The whole-corpus version of the same
    /// check is `editor-core`'s `untouched_form_round_trip`; what these two add
    /// is the handler layer, and what the handler layer can break is specific to
    /// the values a project holds.
    ///
    /// The committed corpus carries no surrounding-whitespace or leading-newline
    /// value, so the trimming and leading-newline traps live on a synthetic
    /// project instead:
    /// `saving_a_section_nobody_edited_leaves_a_synthetic_whitespace_trap_byte_identical`.
    const ROUND_TRIP_PROJECTS: &[(&str, &str)] = &[
        // `endDate` is the `MISSING` sentinel — the placeholder trap.
        ("0816", "0816_vitrocentre.json"),
        // `description.ar` is a tag outside `UI_LANGUAGES`, and `keywords` carries
        // rows tagged `ar` too — the only project here exercising a language
        // outside the four in `untouched_body`'s `Multilingual` and
        // `MultilingualRows` arms through the handler layer rather than only the
        // whole-corpus unit test.
        ("0820", "0820_lhtt.json"),
    ];

    /// Drives every section of `published` through the real routes as an
    /// untouched save, then asserts the stored draft's canonical write matches
    /// `committed`. Shared by the real-corpus round trip and the synthetic-draft
    /// one below, so both exercise the same handler-layer plumbing.
    ///
    /// What it adds over the unit-level round trip is the handler layer — the
    /// section scoping, the draft that starts as the published project, and the
    /// storage round-trip through the `payload` column. A bug in any of those
    /// rewrites a published file while every unit test stays green.
    async fn assert_untouched_save_round_trips(
        app: &axum::Router,
        session: &str,
        state: &EditorState,
        shortcode: &str,
        published: &ProjectRaw,
        committed: &str,
        label: &str,
    ) {
        // Every section, as a reader who opened each one and pressed save.
        for section in registry::sections_for(Audience::RduOnly) {
            let body = untouched_body(&ProjectDraft::from_raw(published), section);
            let uri = format!("/editor/projects/{shortcode}/sections/{}", section.id);
            let response = as_session(app, enhanced(&uri, &body), session).await;
            assert_eq!(response.status(), StatusCode::OK, "{label} {}", section.id);
        }

        let row = DraftRepository::find(&*state.editor, &normalize_shortcode(shortcode))
            .await
            .expect("read")
            .unwrap_or_else(|| panic!("{label} should have a draft row"));
        let stored: ProjectDraft = serde_json::from_str(&row.payload).expect("a stored payload parses");
        let written = write_draft(&stored).expect("the draft should write");
        // The first differing line rather than two whole files: a failure
        // here names a place, and dumping 200 lines of Arabic description
        // to say a grant number moved is unreadable.
        if written != committed {
            let place = committed
                .lines()
                .zip(written.lines())
                .enumerate()
                .find(|(_, (before, after))| before != after)
                .map_or_else(
                    || {
                        format!(
                            "every shared line matches; lengths differ: committed {} bytes, written {}",
                            committed.len(),
                            written.len()
                        )
                    },
                    |(line, (before, after))| {
                        format!("line {}:\n  committed: {before}\n  written:   {after}", line + 1)
                    },
                );
            panic!("saving every untouched section rewrote {label}\n{place}");
        }
    }

    #[tokio::test]
    async fn saving_a_section_nobody_edited_leaves_the_committed_file_byte_identical() {
        // The end-to-end form of `editor-core`'s `untouched_form_round_trip`,
        // through the real routes: that test builds the body a control would
        // post, and this one drives every section of a real project with the
        // values the rendered form actually carries, then writes the stored
        // draft back through the canonical writer.
        let (state, _) = test_state("section-round-trip").await;
        let user = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        for (shortcode, filename) in ROUND_TRIP_PROJECTS {
            let published = state
                .published
                .get(shortcode)
                .unwrap_or_else(|| panic!("{shortcode} is committed"));
            let committed =
                std::fs::read_to_string(editor_core::checkout_dpe_data_dir().join("projects").join(filename))
                    .unwrap_or_else(|error| panic!("reading {filename}: {error}"));

            assert_untouched_save_round_trips(&app, &session, &state, shortcode, published, &committed, filename).await;
        }
    }

    /// A project like 0816, but with `shortDescription` ending in a space and
    /// `description.en` beginning with a newline: the trimming and
    /// leading-newline traps that no committed project carries, so this
    /// synthesises them.
    fn with_whitespace_traps(base: &ProjectRaw) -> ProjectRaw {
        let mut project = base.clone();
        let mut short_description = project.short_description.trim().to_string();
        short_description.push(' ');
        project.short_description = short_description;
        let english = project.description.get("en").cloned().unwrap_or_default();
        project
            .description
            .insert("en".to_string(), format!("\n{}", english.trim_start()));
        project
    }

    /// A `PublishedProjects` holding just `project`, round-tripped through
    /// `PublishedProjects::load_from` — the only public way to build one — since
    /// its backing map is private outside `editor-core`.
    fn published_set_of(project: &ProjectRaw) -> PublishedProjects {
        let dir = std::env::temp_dir().join(format!("editor-web-synthetic-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir should be creatable");
        let bytes = write_project(project).expect("the synthetic project should serialize");
        std::fs::write(dir.join("synthetic.json"), bytes).expect("the temp file should be writable");
        let (published, errors) = PublishedProjects::load_from(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(errors.is_empty(), "the synthetic project should load cleanly: {errors:?}");
        published
    }

    #[tokio::test]
    async fn saving_a_section_nobody_edited_leaves_a_synthetic_whitespace_trap_byte_identical() {
        // A positive canary for the test above, which asserts an *absence* of
        // change: over a corpus with no whitespace trap left it would pass while
        // proving nothing. No committed project carries one, so this drives the
        // same end-to-end path over a project built to carry both.
        let (mut state, _) = test_state("section-round-trip-synthetic").await;
        let synthetic = with_whitespace_traps(state.published.get("0816").expect("0816 is committed"));
        assert!(
            synthetic.short_description.ends_with(' '),
            "the synthetic project should carry the trailing-space trap"
        );
        assert!(
            synthetic.description.get("en").is_some_and(|text| text.starts_with('\n')),
            "the synthetic project should carry the leading-newline trap"
        );
        state.published = Arc::new(published_set_of(&synthetic));

        let user = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let committed = write_project(&synthetic).expect("the synthetic project should serialize");
        assert_untouched_save_round_trips(
            &app,
            &session,
            &state,
            &synthetic.shortcode,
            &synthetic,
            &committed,
            "synthetic 0816",
        )
        .await;
    }

    #[tokio::test]
    async fn the_round_trip_projects_still_carry_the_traps_they_were_chosen_for() {
        // A positive canary for the corpus round trip above, which asserts an
        // *absence* of change: over a corpus with the trap edited out it would
        // pass while proving nothing, and nobody could tell.
        let (state, _) = test_state("section-round-trip-canary").await;
        let vitrocentre = state.published.get("0816").expect("0816 is committed");
        assert!(
            shared_metadata::is_placeholder(&vitrocentre.end_date),
            "0816 was chosen for a MISSING endDate"
        );

        let lhtt = state.published.get("0820").expect("0820 is committed");
        assert!(
            lhtt.description.contains_key("ar"),
            "0820 was chosen for an `ar` description tag outside UI_LANGUAGES, exercising the extra-language-tag branch of `untouched_body`'s Multilingual arm"
        );
        assert!(
            lhtt.keywords.iter().any(|keyword| keyword.contains_key("ar")),
            "0820 was chosen for an `ar` keywords row outside UI_LANGUAGES, exercising a language outside the four in `untouched_body`'s MultilingualRows arm"
        );
    }

    /// The urlencoded body an untouched render of `section` would post.
    ///
    /// Built from the registry rather than hand-listed, so a field that gains a
    /// shape is carried here without this helper being edited — and a control
    /// holding a placeholder sentinel posts empty, which is the trap the
    /// round-trip above exists to catch.
    fn untouched_body(draft: &ProjectDraft, section: &Section) -> String {
        use editor_core::form::Shape;
        use editor_core::multilingual::UI_LANGUAGES;

        let mut pairs: Vec<(String, String)> = Vec::new();
        for field in section.fields_for(Audience::RduOnly) {
            match field.shape {
                Some(Shape::Text(_)) => {
                    let rendered = draft
                        .get(field.id)
                        .and_then(|value| value.as_str())
                        .filter(|text| !shared_metadata::is_placeholder(text))
                        .unwrap_or_default();
                    pairs.push((field.id.to_string(), rendered.to_string()));
                }
                Some(Shape::Multilingual) => {
                    let stored = draft.multilingual(field.id);
                    let extra: Vec<&str> = stored.extra_tags().collect();
                    for tag in UI_LANGUAGES.iter().copied().chain(extra) {
                        pairs.push((format!("{}.{tag}", field.id), stored.get(tag).unwrap_or_default().to_string()));
                    }
                }
                Some(Shape::StringList(_)) => {
                    for value in draft
                        .get(field.id)
                        .and_then(|value| value.as_array())
                        .into_iter()
                        .flatten()
                        .filter_map(|value| value.as_str())
                    {
                        pairs.push((field.id.to_string(), value.to_string()));
                    }
                }
                Some(Shape::ReferenceRows(_)) => {
                    let rows = draft.get(field.id).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                    if rows.is_empty() {
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, row) in rows.iter().enumerate() {
                        let key = format!("r{position}");
                        let prefix = format!("{}.{key}", field.id);
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        if field.vocabulary.is_some() {
                            pairs.push((format!("{prefix}.pick.q"), String::new()));
                        }
                        for (member, name) in [("type", "type"), ("url", "url"), ("text", "label")] {
                            pairs.push((
                                format!("{prefix}.ref.{name}"),
                                row.get(member).and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                            ));
                        }
                    }
                }
                Some(Shape::PublicationRows) => {
                    let rows = draft.get(field.id).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                    if rows.is_empty() {
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, row) in rows.iter().enumerate() {
                        let key = format!("r{position}");
                        let prefix = format!("{}.{key}", field.id);
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        pairs.push((
                            format!("{prefix}.text"),
                            row.get("text").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                        ));
                        pairs.push((
                            format!("{prefix}.pid"),
                            row.get("pid")
                                .and_then(|pid| pid.get("url"))
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string(),
                        ));
                    }
                }
                Some(Shape::FundingRows) => {
                    // The discriminant is on the field, so both branches post once
                    // rather than per row.
                    let held = draft.get(field.id);
                    let is_grants = !held.is_some_and(|v| v.is_string());
                    pairs.push((
                        format!("{}.kind", field.id),
                        if is_grants { "grants" } else { "text" }.to_string(),
                    ));
                    pairs.push((
                        format!("{}.text", field.id),
                        held.and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                    ));
                    let grants = held.and_then(|v| v.as_array()).cloned().unwrap_or_default();
                    if grants.is_empty() {
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, grant) in grants.iter().enumerate() {
                        let key = format!("r{position}");
                        let prefix = format!("{}.{key}", field.id);
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        for id in grant
                            .get("funders")
                            .and_then(|v| v.as_array())
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str())
                        {
                            pairs.push((format!("{prefix}.funder"), id.to_string()));
                        }
                        // The trailing blank funder control.
                        pairs.push((format!("{prefix}.funder"), String::new()));
                        for member in ["number", "name", "url"] {
                            pairs.push((
                                format!("{prefix}.{member}"),
                                grant.get(member).and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                            ));
                        }
                    }
                }
                Some(Shape::TextOrReferenceRows(_)) => {
                    // A row is a variant. Both branches are in the DOM and the
                    // inactive one is only `hidden`, so an untouched form posts
                    // *both* candidates plus the discriminant — which is exactly
                    // what the applier must narrow with the discriminant alone.
                    let rows = draft
                        .get(field.id)
                        .and_then(|value| value.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if rows.is_empty() {
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, row) in rows.iter().enumerate() {
                        let key = format!("r{position}");
                        let prefix = format!("{}.{key}", field.id);
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        let kind = editor_core::form::stored_kind(field.id, row);
                        let is_reference = kind == editor_core::form::REFERENCE_KIND;
                        pairs.push((format!("{prefix}.kind"), kind.to_string()));
                        // A vocabulary search posts its query, empty untouched: on every
                        // disciplines row (the SNSF branch), else only on the reference branch.
                        let searches = match field.vocabulary {
                            Some(editor_core::vocabulary::List::Disciplines) => true,
                            Some(_) => is_reference,
                            None => false,
                        };
                        if searches {
                            pairs.push((format!("{prefix}.pick.q"), String::new()));
                        }
                        // Every disciplines row posts the SNSF code in a hidden input.
                        if field.id == editor_core::disciplines::FIELD {
                            pairs.push((
                                format!("{prefix}.snsf"),
                                editor_core::disciplines::snsf_row(row)
                                    .map(|discipline| discipline.code.clone())
                                    .unwrap_or_default(),
                            ));
                        }
                        // The reference branch, empty on a text row.
                        for (member, name) in [("type", "type"), ("url", "url"), ("text", "label")] {
                            pairs.push((
                                format!("{prefix}.ref.{name}"),
                                row.get(member).and_then(|value| value.as_str()).unwrap_or_default().to_string(),
                            ));
                        }
                        // The text branch, empty on a reference row. A control per
                        // offered language plus whatever tags the value carries.
                        let texts = if is_reference {
                            editor_core::multilingual::DraftMultilingual::default()
                        } else {
                            editor_core::multilingual::as_multilingual(row)
                        };
                        for tag in UI_LANGUAGES.iter().copied().chain(texts.extra_tags()) {
                            pairs
                                .push((format!("{prefix}.text.{tag}"), texts.get(tag).unwrap_or_default().to_string()));
                        }
                    }
                }
                Some(Shape::AttributionRows) => {
                    let rows = draft
                        .get(field.id)
                        .and_then(|value| value.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if rows.is_empty() {
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, row) in rows.iter().enumerate() {
                        let key = format!("r{position}");
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        pairs.push((
                            format!("{}.{key}.contributor", field.id),
                            row.get("contributor").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                        ));
                        for role in row
                            .get("contributorType")
                            .and_then(|v| v.as_array())
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str())
                        {
                            pairs.push((format!("{}.{key}.role", field.id), role.to_string()));
                        }
                        pairs.push((format!("{}.{key}.role", field.id), String::new()));
                    }
                }
                Some(Shape::AgentRows | Shape::StringRows) => {
                    let rows = draft
                        .get(field.id)
                        .and_then(|value| value.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if rows.is_empty() {
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, row) in rows.iter().enumerate() {
                        let key = format!("r{position}");
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        pairs.push((format!("{}.{key}", field.id), row.as_str().unwrap_or_default().to_string()));
                    }
                }
                Some(Shape::MultilingualRows) => {
                    let rows = draft
                        .get(field.id)
                        .and_then(|value| value.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if rows.is_empty() {
                        // The empty marker, without which the field reads as
                        // absent and the last removal would not stick.
                        pairs.push((format!("{}.row", field.id), String::new()));
                    }
                    for (position, row) in rows.iter().enumerate() {
                        let key = format!("r{position}");
                        pairs.push((format!("{}.row", field.id), key.clone()));
                        let stored = editor_core::multilingual::as_multilingual(row);
                        for (tag, text) in stored.iter() {
                            pairs.push((format!("{}.{key}.lang", field.id), tag.to_string()));
                            pairs.push((format!("{}.{key}.text", field.id), text.to_string()));
                        }
                    }
                }
                Some(Shape::Url(slot)) => {
                    let rendered = draft
                        .url_slot(slot)
                        .filter(|text| !shared_metadata::is_placeholder(text))
                        .unwrap_or_default();
                    pairs.push((field.id.to_string(), rendered.to_string()));
                }
                // Only where the project holds one: a radio group with nothing
                // checked and a `<select>` on a project with no value both
                // submit no name, which is what leaves the field alone.
                Some(Shape::Choice(_)) => {
                    if let Some(value) = draft.get(field.id).and_then(|value| value.as_str()) {
                        pairs.push((field.id.to_string(), value.to_string()));
                    }
                }
                None => {}
            }
        }
        pairs
            .iter()
            .map(|(name, value)| format!("{}={}", crate::fixtures::urlencode(name), crate::fixtures::urlencode(value)))
            .collect::<Vec<_>>()
            .join("&")
    }

    #[tokio::test]
    async fn an_approved_change_not_yet_published_says_it_is_waiting_for_a_release() {
        // Informational, not a lock: approve is the only outcome that
        // does not hand the project back, so the form has to stay editable.
        let (state, _) = test_state("section-awaiting-release").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        a_record_waiting_for_a_release(&state, user.id).await;

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;

        assert!(has_box(&body, "RDU approved this project"), "REQ-2.5 notice is missing: {body}");
        assert!(body.contains("same working day"), "REQ-2.6 wait must be stated with it: {body}");
        assert!(
            body.contains("Save draft"),
            "the form must stay editable after an approval: {body}"
        );
    }

    #[tokio::test]
    async fn a_newer_round_that_asks_something_of_the_depositor_hides_the_awaited_approval() {
        // Approval leaves the form editable and a later request_changes or discard
        // keeps the approved record, so both boxes are reachable at once.
        let rounds = [
            (
                ReviewOutcome::ChangesRequested,
                "RDU asked for changes",
                "Please add a German description.",
            ),
            (ReviewOutcome::Rejected, "RDU rejected this submission", "This is out of scope."),
        ];
        for (outcome, heading, note) in rounds {
            let (state, _) = test_state(&format!("section-awaiting-then-{outcome}")).await;
            let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
            let session = a_session(&state, user.id).await;
            a_round(&state, user.id, ReviewOutcome::Approved, "Looks good.").await;
            a_record_waiting_for_a_release(&state, user.id).await;
            a_round(&state, user.id, outcome, note).await;
            let app = test_app(&state);

            let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;
            assert!(has_box(&body, heading), "{outcome}: {body}");
            assert!(body.contains(note), "{outcome}: the round's note: {body}");
            assert!(!has_box(&body, "RDU approved this project"), "{outcome}: {body}");
        }
    }

    #[tokio::test]
    async fn an_approved_change_already_published_does_not_claim_to_be_waiting() {
        // Matches published data, so Online; "Waiting" here would be a stale label.
        let (state, _) = test_state("section-awaiting-online").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        let published = state.published.get("0801d").expect("a published fixture");
        ApprovedRecordRepository::create(
            &*state.editor,
            &editor_core::records::ApprovedRecord {
                id: uuid::Uuid::new_v4(),
                shortcode: "0801d".to_string(),
                payload: serde_json::to_string(&ProjectDraft::from_raw(published)).expect("serializes"),
                approved_by: Some(user.id),
                approved_at: chrono::Utc::now(),
            },
        )
        .await
        .expect("create");

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;

        assert!(!body.contains("RDU approved this project"), "already published: {body}");
    }

    #[tokio::test]
    async fn an_unreadable_approved_record_makes_no_release_promise() {
        let (state, _) = test_state("section-awaiting-unreadable").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        ApprovedRecordRepository::create(
            &*state.editor,
            &editor_core::records::ApprovedRecord {
                id: uuid::Uuid::new_v4(),
                shortcode: "0801d".to_string(),
                payload: "{ not json".to_string(),
                approved_by: Some(user.id),
                approved_at: chrono::Utc::now(),
            },
        )
        .await
        .expect("create");

        let body = body_string(as_session(&app, get(OVERVIEW), &session).await).await;

        assert!(body.contains("Save draft"), "the form rendered: {body}");
        assert!(!body.contains("RDU approved this project"), "unreadable record: {body}");
        assert!(!body.contains("same working day"), "unreadable record: {body}");
    }

    #[tokio::test]
    async fn an_approved_record_the_published_set_dropped_makes_no_release_promise() {
        // Once published (`id` and `pid` set) but gone from the published set.
        let (state, _) = test_state("section-awaiting-removed").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["9999"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);

        assert!(
            state.published.get("9999").is_none(),
            "the shortcode must be outside the published set"
        );
        let mut dropped = ProjectDraft::default();
        dropped.set("id", serde_json::json!("https://ark.example.test/ark:/72163/1/9999"));
        dropped.set("pid", serde_json::json!("ark:/72163/1/9999"));
        ApprovedRecordRepository::create(
            &*state.editor,
            &editor_core::records::ApprovedRecord {
                id: uuid::Uuid::new_v4(),
                shortcode: "9999".to_string(),
                payload: serde_json::to_string(&dropped).expect("serializes"),
                approved_by: Some(user.id),
                approved_at: chrono::Utc::now(),
            },
        )
        .await
        .expect("create");

        let body = body_string(as_session(&app, get("/editor/projects/9999/sections/overview"), &session).await).await;

        assert!(body.contains("Save draft"), "the form rendered: {body}");
        assert!(!body.contains("RDU approved this project"), "dropped upstream: {body}");
        assert!(!body.contains("same working day"), "dropped upstream: {body}");
    }

    #[tokio::test]
    async fn an_approved_created_project_says_it_is_waiting_for_its_first_release() {
        // Its seed carries `id` and `pid` like a dropped project, but it was never published.
        let (state, _) = test_state("section-awaiting-created").await;
        let rdu = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["08ab"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        as_session(
            &app,
            post("/editor/projects/new", "shortcode=08AB&name=Basler+Fotoarchiv"),
            &rdu_session,
        )
        .await;
        ApprovedRecordRepository::create(
            &*state.editor,
            &editor_core::records::ApprovedRecord {
                id: uuid::Uuid::new_v4(),
                shortcode: "08ab".to_string(),
                payload: serde_json::to_string(&stored_draft(&state, "08ab").await).expect("serializes"),
                approved_by: Some(rdu.id),
                approved_at: chrono::Utc::now(),
            },
        )
        .await
        .expect("create");

        let body = body_string(as_session(&app, get("/editor/projects/08AB/sections/overview"), &session).await).await;

        assert!(has_box(&body, "RDU approved this project"), "{body}");
        assert!(body.contains("same working day"), "{body}");
    }

    #[tokio::test]
    async fn discarding_a_created_projects_draft_reseeds_it_rather_than_emptying_it() {
        let (state, _) = test_state("section-discard-created").await;
        let rdu = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["08ab"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        as_session(
            &app,
            post("/editor/projects/new", "shortcode=08AB&name=Basler+Fotoarchiv"),
            &rdu_session,
        )
        .await;
        const CREATED: &str = "/editor/projects/08AB/sections/overview";

        let fresh = body_string(as_session(&app, get(CREATED), &session).await).await;
        assert!(fresh.contains("Basler Fotoarchiv"), "{fresh}");
        as_session(&app, enhanced(CREATED, "name=Renamed+by+the+depositor"), &session).await;

        let opened = body_string(as_session(&app, get(CREATED), &session).await).await;
        assert!(opened.contains("Discard draft"), "{opened}");
        assert!(
            opened.contains("<title>Overview — Renamed by the depositor — "),
            "the heading follows the draft's name, as the project list does: {opened}"
        );
        let confirm = body_string(as_session(&app, enhanced(CREATED, "intent=discard-confirm"), &session).await).await;
        assert!(confirm.contains("since the project was created"), "{confirm}");

        let response = as_session(&app, enhanced(CREATED, "intent=discard"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let after = body_string(response).await;
        assert_eq!(
            stored_draft(&state, "08ab").await,
            editor_core::creation::reseed("08AB", "Basler Fotoarchiv"),
            "shortcode, id, pid and citation are kept; the name is not"
        );
        assert!(CreatedProjectRepository::find(&*state.editor, "08ab").await.unwrap().is_some());

        assert!(after.contains("with only its shortcode and identifiers"), "{after}");
        let reloaded = body_string(as_session(&app, get(CREATED), &session).await).await;
        assert!(
            reloaded.contains("Basler Fotoarchiv"),
            "the heading falls back to the registered name: {reloaded}"
        );
        assert!(
            !after.contains(r#"value="Basler Fotoarchiv""#) && !after.contains(r#"value="Renamed by the depositor""#),
            "the name field is empty: {after}"
        );
        assert!(!after.contains("Discard draft"), "{after}");

        let again = body_string(as_session(&app, enhanced(CREATED, "intent=discard"), &session).await).await;
        assert!(again.contains("already showing the project with only its shortcode"), "{again}");
    }

    #[tokio::test]
    async fn a_created_project_opens_saves_and_submits() {
        let (state, _) = test_state("section-created-submit").await;
        let rdu = a_user(&state, "rdu@dasch.swiss", "An Admin", Group::Rdu, &[]).await;
        let rdu_session = a_session(&state, rdu.id).await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["08ab"]).await;
        let session = a_session(&state, user.id).await;
        let app = test_app(&state);
        as_session(
            &app,
            post("/editor/projects/new", "shortcode=08AB&name=Basler+Fotoarchiv"),
            &rdu_session,
        )
        .await;
        const CREATED: &str = "/editor/projects/08AB/sections/overview";

        assert_eq!(as_session(&app, get(CREATED), &session).await.status(), StatusCode::OK);
        let saved = as_session(&app, enhanced(CREATED, "name=Basler+Fotoarchiv+online"), &session).await;
        assert_eq!(saved.status(), StatusCode::OK);
        assert_eq!(
            stored_draft(&state, "08ab").await.get("name"),
            Some(&json!("Basler Fotoarchiv online"))
        );

        // What the depositor fills in across the other sections, taken from a committed project so
        // every obligation is met; the members creation derived stay as seeded.
        let mut filled = ProjectDraft::from_raw(state.published.get("0803").expect("a committed project"));
        let current = stored_draft(&state, "08ab").await;
        for member in current.fields() {
            filled.set(member, current.get(member).cloned().expect("a stored member"));
        }
        let record = DraftRepository::find(&*state.editor, "08ab")
            .await
            .unwrap()
            .expect("the seeded draft");
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord { payload: serde_json::to_string(&filled).unwrap(), ..record },
        )
        .await
        .unwrap();

        let response =
            as_session(&app, enhanced(CREATED, "name=Basler+Fotoarchiv+online&intent=submit"), &session).await;
        assert_eq!(response.status(), StatusCode::OK, "{}", body_string(response).await);
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "08ab")
            .await
            .unwrap()
            .expect("a pending submission");
        let submitted: ProjectDraft = serde_json::from_str(&submission.payload).unwrap();
        assert_eq!(submitted.get("pid"), Some(&json!("https://ark.dasch.swiss/ark:/72163/1/08AB")));
        assert_eq!(submitted.get("legalInfo"), Some(&json!([])));
    }
}
