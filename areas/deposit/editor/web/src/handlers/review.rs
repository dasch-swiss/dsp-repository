//! The review surfaces: `GET /editor/review`, `GET`/`POST /editor/review/{shortcode}`, and the
//! in-place editor's row actions under `/editor/review/{shortcode}/fields/`.
//!
//! Every handler here takes [`Rdu`], which puts the
//! access rule in one place: RDU access is role-based rather than per-project,
//! so there is no assigned project to check and no per-project 403 to render. A depositor's
//! session gets the 403 page from the extractor, and no session is redirected
//! to login.
//!
//! Four things fail quietly if changed:
//!
//! - **One `POST` URL for every intent.** Claim (`open` from the queue), save and accept-all post
//!   to `/editor/review/{shortcode}`, discriminated by the `intent` pair the submit control
//!   carries. A second write URL would need a `GET` of its own, or a refused write would strand a
//!   reviewer on a bare 405. The row actions are the exception, as on the section form: a row
//!   control is a submit carrying its own `formaction`, and a row action is a save.
//! - **The submitted payload is never rewritten while the submission row exists.** A reviewer's
//!   substitution goes to `review_state`; overwriting `payload` would destroy the depositor's own
//!   value, which is the one thing the absence of a second approver makes it necessary to keep. The
//!   round that ends it copies `payload` into `review_rounds.submitted_payload`.
//! - **A substitution is computed by running the form's own applier** over a clone of the submitted
//!   draft (`editor_core::review::decisions`). That is what makes a reviewer's edit obey the same
//!   trimming, newline and placeholder rules a depositor's does — rules whose whole purpose is that
//!   an untouched value writes no bytes.
//! - **A write answers Datastar's request only, with 200 even when it refuses.** Same rule as the
//!   project form, for the same reason: [`Enhanced`] answers a plain form post before the handler
//!   runs, and Datastar processes a response body only on a 200.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use deposit_shell::apps::{editor_path, EDITOR};
use editor_core::agents::AgentScope;
use editor_core::draft::{ProjectDraft, UrlSlot};
use editor_core::form::{registry, FormBody, Shape};
use editor_core::proposals::{EntityProposal, ProposalOperation, ProposalStatus};
use editor_core::records::{
    normalize_shortcode, ApprovedRecord, DraftRecord, ReviewOutcome, ReviewRound, Submission, SubmissionState,
};
use editor_core::repository::{
    DraftRepository, EntityProposalRepository, RepositoryError, ReviewRoundRepository, SubmissionRepository, Transition,
};
use editor_core::review::{
    approval, decided_draft, decisions, diff, field_notes_suffice, returnable, returned, undecided, ApproveRefusal,
    Decision, FieldDiff, ReturnRefusal, ReviewState, RoundReview,
};
use serde_json::Value;
use shared_metadata::is_valid_shortcode;
use uuid::Uuid;

use crate::form::read::member_label;
use crate::form::INTENT;
use crate::handlers::auth::{Account, Rdu};
use crate::handlers::sections::proposal_fault_message;
use crate::handlers::{navigate, storage_error, Enhanced, StorageSurface};
use crate::pages::review as page;
use crate::shell::EditorState;

const NO_SUBMISSION: &str = "There is no submission waiting for review on this project. It may have just been \
                             withdrawn by the depositor, or reviewed by another RDU member.";
const SAVE_REFUSED_STORAGE: &str = "The review decisions could not be saved. Nothing was changed — try again, and if \
                                    it keeps happening the service needs attention.";
const SAVE_REFUSED_HELD: &str = "Not saved: another reviewer has this submission now. Take it over to keep \
                                 reviewing it.";
const SAVE_REFUSED_GONE: &str = "This submission is no longer waiting for review — somebody withdrew or finished it \
                                 while this page was open. Nothing was saved.";
/// Not the whole message: the fields marked Needs change are appended.
const APPROVE_REFUSED_NEEDS_CHANGE: &str = "Some fields are marked Needs change, so this cannot be approved. Request \
                                            changes to send them back to the depositor, or decide them otherwise. \
                                            Fields:";
const APPROVE_REFUSED_UNDECIDED: &str = "Every change has to be decided before this can be approved. Approving an \
                                         undecided field would commit a value nobody looked at — use \"Accept all \
                                         remaining\" if that is what you mean.";
const APPROVE_REFUSED_UNDECIDED_PROPOSAL: &str = "Every proposed person or organisation has to be decided before \
                                                   this can be approved. Approving one undecided would commit an \
                                                   entity nobody looked at.";
/// Not the whole message: the referencing fields are appended, one join away from being
/// unactionable — "one of these is wrong" is the reading `unresolved_agents`'s own docs reject.
const APPROVE_REFUSED_REJECTED_ENTITY: &str = "This project still refers to a proposed person or organisation that \
                                               is being rejected. Substitute another entity, or accept the \
                                               proposal instead, before approving. Referenced by:";
/// Not the whole message: each proposal and what is wrong with it are appended.
const APPROVE_REFUSED_PROPOSAL: &str = "A proposed person or organisation this approval keeps does not pass the \
                                        rules of its form, so this cannot be approved. Reject the proposal or \
                                        request changes:";
/// Not the whole message: the fields holding the values are appended.
const APPROVE_REFUSED_FORMAT: &str = "Some values are not in the format they need or are longer than their limit, \
                                      so this cannot be approved. Substitute a corrected value, revert the field, \
                                      or request changes. Fields:";
const REJECT_NOTE_REQUIRED: &str =
    "A note is required: it is the only thing the depositor will see. Nothing was changed.";
const RETURN_NOTE_REQUIRED: &str = "A note is required: with no field marked Needs change, it is all the depositor \
                                    is told about what to change. Nothing was changed.";
const RETURN_REFUSED_UNDECIDED: &str = "Every change has to be decided before the project goes back to the \
                                        depositor, or they cannot tell which fields to fix. Mark those Needs \
                                        change; \"Accept all remaining\" accepts the rest. Nothing was changed.";
/// Not the whole message: the accepted fields are appended.
const RETURN_REFUSED_ACCEPTED_INVALID: &str = "An accepted field stays as it is on the depositor's form, so it \
                                               cannot go back empty where a value is required, or in the wrong \
                                               format: the depositor could neither fix it nor submit again. \
                                               Correct its value, or mark it Needs change. Nothing was changed. \
                                               Fields:";
/// Not the whole message: the Needs change fields without a note are appended.
const FIELD_NOTE_REQUIRED: &str = "Write a note on each field marked Needs change, or a general note here: the \
                                   notes are all the depositor is told about what to fix. Nothing was changed. \
                                   Without a note:";
const FINISH_REFUSED_STORAGE: &str = "The review could not be recorded, so this submission is still in the queue. \
                                      Nothing was changed — try again, and if it keeps happening the service needs \
                                      attention.";
const FINISH_REFUSED_UNWRITABLE: &str = "The approved record could not be built from this submission, so nothing \
                                         was changed. The service needs attention before this project can be \
                                         approved.";
/// Not the whole message: the draft error's own text, naming the offending field, is appended.
const APPROVE_REFUSED_UNPUBLISHABLE: &str = "This project, as decided, cannot become a publishable project file, so \
                                             it cannot be approved:";

/// `GET /editor/review` — the queue and the drafts in progress.
pub(crate) async fn queue(State(state): State<EditorState>, Rdu(user): Rdu) -> Response {
    let submissions = match SubmissionRepository::list(&*state.editor).await {
        Ok(submissions) => submissions,
        Err(error) => return storage_error(&state, &user, SURFACE, "read the review queue", &error),
    };
    let drafts = match DraftRepository::list(&*state.editor).await {
        Ok(drafts) => drafts,
        Err(error) => return storage_error(&state, &user, SURFACE, "read the drafts", &error),
    };
    let drafts = drafts_in_progress(&state, drafts, &submissions).await;
    let ids = submissions
        .iter()
        .flat_map(|submission| [submission.submitted_by, submission.reviewed_by])
        .chain(drafts.iter().map(|draft| draft.updated_by));
    let names = match account_names(&state, ids).await {
        Ok(names) => names,
        Err(error) => return storage_error(&state, &user, SURFACE, "read the accounts", &error),
    };
    let created = match crate::shell::created_projects(&state).await {
        Ok(created) => created,
        Err(error) => return storage_error(&state, &user, SURFACE, "read the created projects", &error),
    };
    let label = |stored: &str, payload: &str| {
        let draft = serde_json::from_str::<ProjectDraft>(payload).ok();
        crate::shell::project_label(&state, &created, stored, draft.as_ref())
    };

    // Owned first, borrowed second: a row borrows its formatted instant and its
    // account name, and neither can be produced inside the `map` that builds it.
    let pending: Vec<PendingRow> = submissions
        .iter()
        // The queue lists *pending* submissions. An approved record is waiting to
        // be carried into a pull request, not for a reviewer, so a row for it
        // here would be a queue entry nobody can clear.
        .filter(|submission| submission.state.is_pending())
        .map(|submission| {
            let (shortcode, project_name) = label(&submission.shortcode, &submission.payload);
            PendingRow {
                shortcode,
                project_name,
                last_editor: name_of(&names, submission.submitted_by).map(str::to_string),
                submitted_at: crate::shell::format_instant(submission.submitted_at),
                reviewer: name_of(&names, submission.reviewed_by).map(str::to_string),
                state: submission.state,
            }
        })
        .collect();
    let draft_rows: Vec<DraftStrings> = drafts
        .iter()
        .map(|draft| {
            let (shortcode, project_name) = label(&draft.shortcode, &draft.payload);
            DraftStrings {
                shortcode,
                project_name,
                last_editor: name_of(&names, draft.updated_by).map(str::to_string),
                updated_at: crate::shell::format_instant(draft.updated_at),
            }
        })
        .collect();

    let pending_view: Vec<page::QueueRow<'_>> = pending
        .iter()
        .map(|row| page::QueueRow {
            shortcode: &row.shortcode,
            project_name: row.project_name.as_deref(),
            last_editor: row.last_editor.as_deref(),
            submitted_at: &row.submitted_at,
            reviewer: row.reviewer.as_deref(),
            state: row.state,
        })
        .collect();
    let drafts_view: Vec<page::DraftRow<'_>> = draft_rows
        .iter()
        .map(|row| page::DraftRow {
            shortcode: &row.shortcode,
            project_name: row.project_name.as_deref(),
            last_editor: row.last_editor.as_deref(),
            updated_at: &row.updated_at,
        })
        .collect();

    crate::shell::render(
        &state,
        "Review queue — DaSCH Metadata Editor",
        StatusCode::OK,
        Some(&user),
        page::queue(&pending_view, &drafts_view),
    )
}

/// The drafts somebody is still working on: no submission, edited after the project's newest
/// approval. Submission and approval both leave the draft row in place, so the row alone does not
/// say.
///
/// The newest approved round is the source for "edited since approval", not the approved record:
/// rounds survive the record's release.
async fn drafts_in_progress(
    state: &EditorState,
    drafts: Vec<DraftRecord>,
    submissions: &[Submission],
) -> Vec<DraftRecord> {
    let submitted: HashSet<String> = submissions.iter().map(|s| normalize_shortcode(&s.shortcode)).collect();
    let mut kept = Vec::with_capacity(drafts.len());
    for draft in drafts {
        // Computed once: the submitted set is keyed on the folded form. The store folds the key of
        // its own read, so the draft's shortcode goes to it as stored.
        let key = normalize_shortcode(&draft.shortcode);
        if submitted.contains(&key) {
            continue;
        }
        // A rounds read that fails keeps the draft listed: the queue is the page RDU opens to find
        // work, and one unreadable project must not take the pending table down with it.
        let approved_before = match ReviewRoundRepository::list_for_shortcode(&*state.editor, &draft.shortcode).await {
            Ok(rounds) => rounds
                .iter()
                .find(|round| round.outcome == ReviewOutcome::Approved)
                .map(|round| round.at),
            Err(error) => {
                tracing::warn!(shortcode = %draft.shortcode, error = %error, "could not read the review rounds of a draft");
                None
            }
        };
        if approved_before.is_none_or(|at| draft.updated_at > at) {
            kept.push(draft);
        }
    }
    kept
}

/// One pending row's owned strings, so the view can borrow them.
struct PendingRow {
    shortcode: String,
    project_name: Option<String>,
    last_editor: Option<String>,
    submitted_at: String,
    reviewer: Option<String>,
    state: SubmissionState,
}

/// The same for a draft, which has neither a reviewer nor a submission state.
struct DraftStrings {
    shortcode: String,
    project_name: Option<String>,
    last_editor: Option<String>,
    updated_at: String,
}

/// Which rows `GET /editor/review/{shortcode}` shows.
#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct ShowParams {
    /// `all` shows every field; anything else, including absence, shows only
    /// the changed ones.
    #[serde(default)]
    show: Option<String>,
}

/// `GET /editor/review/{shortcode}` — the field-by-field diff.
pub(crate) async fn show(
    State(state): State<EditorState>,
    Rdu(user): Rdu,
    Path(shortcode): Path<String>,
    Query(params): Query<ShowParams>,
) -> Response {
    let context = match context(&state, &user, &shortcode).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let filter = if params.show.as_deref() == Some("all") {
        page::Filter::All
    } else {
        page::Filter::Changed
    };
    render_page(&state, &user, &context, filter, None)
}

/// `POST /editor/review/{shortcode}` — claim the submission, or record decisions.
#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "review decision",
        auth.actor = tracing::field::Empty,
        project.shortcode = tracing::field::Empty,
        review.intent = tracing::field::Empty,
        review.outcome = tracing::field::Empty,
    )
)]
pub(crate) async fn act(
    State(state): State<EditorState>,
    Rdu(mut user): Rdu,
    Path(shortcode): Path<String>,
    _: Enhanced,
    // Last, because it consumes the body. A pair list rather than a struct, for
    // the reason `editor_core::form` gives: `serde_urlencoded` errors on a
    // repeated key and cannot deserialize a struct holding a `Vec`.
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    let span = tracing::Span::current();
    span.record("auth.actor", tracing::field::display(user.id));
    span.record("project.shortcode", tracing::field::display(&shortcode));

    let body = FormBody::from_pairs(pairs);
    let filter = posted_filter(&body);
    let intent = body.get(INTENT).unwrap_or(page::SAVE);
    span.record("review.intent", tracing::field::display(intent));
    // The queue's control has no region to patch, so `open` answers with the
    // review page whatever happened: a refusal answered as a region would be
    // dropped there, and the review page shows the real state.
    let review_page = format!("{EDITOR}/review/{shortcode}");

    let mut context = match context(&state, &user, &shortcode).await {
        Ok(context) => context,
        Err(response) => {
            span.record("review.outcome", "refused");
            if intent == page::OPEN {
                return navigate(&review_page);
            }
            return response;
        }
    };

    if aimed_elsewhere(&context, &body) {
        span.record("review.outcome", "gone");
        return refused(&context, filter, SAVE_REFUSED_GONE);
    }

    // An autosave is the one post with no intent. A page whose reader does not hold the submission
    // renders none, so one arriving from such a reader is a tab left open across a take-over, and
    // saving it would take the submission back with whatever that tab shows. Enter's save still
    // claims it, as the take-over does.
    if body.get(INTENT).is_none() && context.held_by_another() {
        span.record("review.outcome", "held_elsewhere");
        return refused(&context, filter, SAVE_REFUSED_HELD);
    }

    // Persisted before either branch below, for the same reason the field decisions are read from
    // the body rather than from storage: `ReviewRoundRepository::approve`'s own transaction reads
    // `entity_proposals.decision` straight from the database, so a decision typed on this same
    // request has to already be there by the time that runs — unlike a field decision, which
    // `approved_record` reads from `context.state` in memory and needs no such write. Claiming
    // decides nothing, for either vocabulary.
    let claiming = matches!(intent, page::CLAIM | page::OPEN);
    if !claiming {
        if let Err(response) = store_entity_decisions(&state, &user, &mut context, &body).await {
            return response;
        }
    }

    // The decisions on screen are read before any branch, so a terminating
    // action acts on what the reviewer is looking at rather than on what was
    // last saved. Approve especially: the two differ exactly when somebody
    // decided a row and went straight to Approve without saving first.
    if finishes(intent) {
        context.state = decisions(
            &body,
            &context.rows,
            &context.state,
            &context.submitted,
            false,
            context.published.is_some(),
        );
        return finish(&state, &mut user, &context, &body, filter, intent).await;
    }

    record(&state, &user, &mut context, &body, intent, Answer::SAVED).await
}

/// Whether the body was posted from a page rendering another submission than the one now pending
/// under this shortcode: the round it showed has ended, so nothing it carries may be written to the
/// next one. The queue's open control and the take-over banner post no id and are not refused.
fn aimed_elsewhere(context: &Context<'_>, body: &FormBody) -> bool {
    body.get(page::SUBMISSION)
        .is_some_and(|posted| posted != context.submission.id.to_string())
}

/// Which rows a write's answer shows. Carried in the body rather than re-derived: the form knows
/// which view it was rendered into, and a save that silently returned a reviewer from "every field"
/// to "changed only" would look like rows disappearing.
fn posted_filter(body: &FormBody) -> page::Filter {
    if body.get(page::SHOW) == Some(page::SHOW_ALL) {
        page::Filter::All
    } else {
        page::Filter::Changed
    }
}

/// `POST /editor/review/{shortcode}/fields/{field}/add` — one more blank row in a changed field's
/// in-place editor.
///
/// The tile's add control is a submit button carrying a `formaction`, so the whole form comes
/// with it and is saved as a save saves it. The blank row is a rendering, not stored: the tile's
/// hidden `{field}.row` carries its key back on the next post.
pub(crate) async fn add_row(
    State(state): State<EditorState>,
    Rdu(user): Rdu,
    Path((shortcode, field)): Path<(String, String)>,
    _: Enhanced,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    row_action(&state, &user, &shortcode, &field, pairs, None).await
}

/// `POST /editor/review/{shortcode}/fields/{field}/{key}/remove` — drop one row of a changed
/// field's in-place editor. The key comes from the URL, as on the section form.
pub(crate) async fn remove_row(
    State(state): State<EditorState>,
    Rdu(user): Rdu,
    Path((shortcode, field, key)): Path<(String, String, String)>,
    _: Enhanced,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    row_action(&state, &user, &shortcode, &field, pairs, Some(&key)).await
}

/// Add or remove a row, then save exactly as a save does.
///
/// Removing drops the row's key from `{field}.row` before anything reads the body; there is no
/// separate delete. Only a changed, row-shaped field is accepted. A posted Revert is stored, not
/// refused: the editor is still on screen until the next render.
#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "review row action",
        auth.actor = tracing::field::Empty,
        project.shortcode = tracing::field::Empty,
        form.field = tracing::field::Empty,
        review.outcome = tracing::field::Empty,
    )
)]
async fn row_action(
    state: &EditorState,
    user: &Account,
    shortcode: &str,
    field_id: &str,
    pairs: Vec<(String, String)>,
    removing: Option<&str>,
) -> Response {
    let span = tracing::Span::current();
    span.record("auth.actor", tracing::field::display(user.id));
    span.record("project.shortcode", tracing::field::display(shortcode));
    span.record("form.field", tracing::field::display(field_id));

    let removed_at = removing.and_then(|key| FormBody::row_position(&pairs, field_id, key));
    let body = FormBody::from_pairs(match removing {
        Some(key) => FormBody::pairs_without_row(pairs, field_id, key),
        None => pairs,
    });

    let mut context = match context(state, user, shortcode).await {
        Ok(context) => context,
        Err(response) => {
            span.record("review.outcome", "refused");
            return response;
        }
    };

    if aimed_elsewhere(&context, &body) {
        span.record("review.outcome", "gone");
        return refused(&context, posted_filter(&body), SAVE_REFUSED_GONE);
    }

    let Some(field) = context
        .rows
        .iter()
        .filter(|row| row.changed())
        .find(|row| row.field == field_id)
        .and_then(|row| registry::field(&row.field))
        .filter(|field| field.shape.is_some_and(Shape::has_rows))
    else {
        span.record("review.outcome", "unknown_field");
        return crate::shell::not_found(state, user);
    };

    if let Err(response) = store_entity_decisions(state, user, &mut context, &body).await {
        return response;
    }

    let answer = Answer {
        outcome: if removing.is_some() { "row_removed" } else { "row_added" },
        posted: Some(&body),
        adding: removing.is_none().then_some(field.id),
        removed: removed_at.map(|at| (field.id, at)),
    };
    record(state, user, &mut context, &body, page::SAVE, answer).await
}

/// Persist the proposal decisions the body carries, or the refusal to answer with.
#[expect(
    clippy::result_large_err,
    reason = "the Err is the refusal the handler returns as-is, once per request"
)]
async fn store_entity_decisions(
    state: &EditorState,
    user: &Account,
    context: &mut Context<'_>,
    body: &FormBody,
) -> Result<(), Response> {
    if let Err(error) = apply_entity_decisions(state, &mut context.entity_proposals, body, user.id, Utc::now()).await {
        tracing::Span::current().record("review.outcome", "store_failed");
        tracing::error!(error = %error, "an entity proposal decision could not be recorded");
        return Err(refused(context, posted_filter(body), SAVE_REFUSED_STORAGE));
    }
    Ok(())
}

/// How a write that stored answers: the outcome its span records, and what the region keeps of
/// the posted body.
struct Answer<'a> {
    outcome: &'static str,
    /// Both as on [`page::ReviewView`].
    posted: Option<&'a FormBody>,
    adding: Option<&'a str>,
    removed: Option<(&'a str, usize)>,
}

impl Answer<'static> {
    /// A save's: the region renders what is stored.
    const SAVED: Self = Answer { outcome: "saved", posted: None, adding: None, removed: None };
}

/// Whether `intent` ends the round, after a confirmation prompt of its own.
fn finishes(intent: &str) -> bool {
    matches!(intent, page::APPROVE | page::REQUEST_CHANGES | page::REJECT)
}

/// The confirmation prompt the body says was open when it was posted, unless "Not now" closed it.
fn open_prompt<'a>(body: &'a FormBody, intent: &str) -> Option<&'a str> {
    if intent == page::NOT_NOW {
        return None;
    }
    body.get(page::PROMPT).filter(|open| finishes(open))
}

/// Claim the submission, or store the field decisions, the substitutes and the working note the
/// body carries and claim it. A save and a row action both store through here, so a row action
/// stores exactly what a save does. This writes `review_state` while the round runs;
/// `sections::submit` seeds a new submission's initial value (`carried_state`). The entity
/// decisions are stored before this runs.
async fn record(
    state: &EditorState,
    user: &Account,
    context: &mut Context<'_>,
    body: &FormBody,
    intent: &str,
    answer: Answer<'_>,
) -> Response {
    let span = tracing::Span::current();
    let filter = posted_filter(body);
    let claiming = matches!(intent, page::CLAIM | page::OPEN);
    let review_page = format!("{EDITOR}/review/{}", context.shortcode);

    let now = Utc::now();
    let saved_at = crate::shell::format_time(now);
    let mut submission = context.submission.clone();
    let notice = if claiming {
        page::Notice::Claimed
    } else {
        let accept_all = intent == page::ACCEPT_ALL;
        context.state = decisions(
            body,
            &context.rows,
            &context.state,
            &context.submitted,
            accept_all,
            context.published.is_some(),
        );
        submission.review_state = match serde_json::to_string(&context.state) {
            Ok(_) if context.state.is_empty() => None,
            Ok(stored) => Some(stored),
            Err(error) => {
                span.record("review.outcome", "serialize_failed");
                tracing::error!(error = %error, "review decisions could not be serialized");
                return refused(context, filter, SAVE_REFUSED_STORAGE);
            }
        };
        // The note as typed, kept on the pending submission. It is the *working*
        // note — the one the round takes a copy of when it ends — and it is
        // saved here because backing out of a confirmation posts a save:
        // without this, declining a reject discards a carefully written reason
        // and the reviewer has to write it again from memory. Absent from the
        // body leaves the stored one alone, so a save from the diff form (which
        // renders no note control) cannot clear it.
        if let Some(note) = body.get(page::NOTE) {
            submission.reviewer_note = (!note.trim().is_empty()).then(|| note.trim().to_string());
        }
        page::Notice::Saved(&saved_at)
    };

    // Recording anything about a submission is reviewing it, so both intents
    // claim it. That is what gives `SubmissionState::InReview` a producer, and
    // what makes a second reviewer's banner appear without a lock: nothing is
    // blocked, the last explicit save wins (`act` refuses a non-holder's
    // autosave), and the queue says who touched it last.
    submission.state = SubmissionState::InReview;
    submission.reviewed_by = Some(user.id);
    submission.reviewed_at = Some(now);

    match SubmissionRepository::update(&*state.editor, &submission).await {
        Ok(()) => {
            span.record("review.outcome", answer.outcome);
            tracing::info!(
                review.decided = context.changed_fields().len() - undecided(&context.rows, &context.state),
                "recorded a review decision"
            );
            // Only now: on a refusal nothing was written, so a page claiming
            // this reader holds the submission would hide the take-over banner
            // and name them as the reviewer while the row still says somebody
            // else has it.
            context.submission = submission;
            context.reviewer_name = Some(user.actor.display_name.clone());
            context.held_by_viewer = true;
            if intent == page::OPEN {
                return navigate(&review_page);
            }
            let prompt = open_prompt(body, intent).map(|open| (open, working_note(context, body)));
            region(context, filter, Some(notice), &answer, prompt)
        }
        // The submission went while this page was open — withdrawn, or finished
        // by another reviewer. Reported rather than retried: there is nothing
        // left to decide, and re-creating it would resurrect a record somebody
        // deliberately removed.
        Err(RepositoryError::NotFound { .. }) => {
            span.record("review.outcome", "gone");
            if intent == page::OPEN {
                return navigate(&review_page);
            }
            refused(context, filter, SAVE_REFUSED_GONE)
        }
        Err(error) => {
            span.record("review.outcome", "store_failed");
            tracing::error!(error = %error, "could not record a review decision");
            if intent == page::OPEN {
                return navigate(&review_page);
            }
            refused(context, filter, SAVE_REFUSED_STORAGE)
        }
    }
}

/// End the review round: approve, request changes or reject.
///
/// Each asks for confirmation first, on the same URL, so a refused write
/// re-renders somewhere that still answers `GET`. The confirmation is also
/// where the general note is collected — required for reject, and for request-changes unless
/// every Needs change field has its own note ([`returnable`]); enforced here only (see
/// `confirm_note`).
async fn finish(
    state: &EditorState,
    user: &mut Account,
    context: &Context<'_>,
    body: &FormBody,
    filter: page::Filter,
    intent: &str,
) -> Response {
    let span = tracing::Span::current();

    // Not the second post yet: render the prompt, carrying whatever is typed.
    if body.get(page::CONFIRMED).is_none() {
        span.record("review.outcome", "confirming");
        let prompt = Prompt { intent, note: working_note(context, body), refusal: None };
        return asking(context, filter, prompt);
    }

    let note = working_note(context, body);
    let outcome = match intent {
        page::APPROVE => ReviewOutcome::Approved,
        page::REQUEST_CHANGES => ReviewOutcome::ChangesRequested,
        _ => ReviewOutcome::Rejected,
    };

    if outcome.always_requires_note() && note.trim().is_empty() {
        return note_required(
            context,
            filter,
            Prompt { intent, note, refusal: Some(REJECT_NOTE_REQUIRED) },
            outcome,
        );
    }

    if outcome == ReviewOutcome::ChangesRequested {
        if let Err(refusal) = returnable(&context.submitted, &context.rows, &context.state, note) {
            let message = match refusal {
                ReturnRefusal::Undecided { count } => {
                    span.record("review.outcome", "undecided");
                    tracing::info!(review.undecided = count, "refused a request for changes with undecided changes");
                    RETURN_REFUSED_UNDECIDED.to_string()
                }
                ReturnRefusal::AcceptedInvalid { fields } => {
                    span.record("review.outcome", "accepted_invalid");
                    tracing::info!(
                        review.invalid = fields.len(),
                        "refused a request for changes returning an accepted field the depositor could not submit"
                    );
                    let labels: Vec<&str> = fields.iter().map(|field| member_label(field)).collect();
                    format!("{RETURN_REFUSED_ACCEPTED_INVALID} {}.", labels.join(", "))
                }
                ReturnRefusal::NoteRequired => {
                    let prompt = Prompt { intent, note, refusal: Some(RETURN_NOTE_REQUIRED) };
                    return note_required(context, filter, prompt, outcome);
                }
                ReturnRefusal::FieldNotesRequired { fields } => {
                    span.record("review.outcome", "field_note_required");
                    tracing::info!(
                        review.unnoted = fields.len(),
                        "refused a request for changes with a Needs change field and no note"
                    );
                    let labels: Vec<&str> = fields.iter().map(|field| member_label(field)).collect();
                    format!("{FIELD_NOTE_REQUIRED} {}.", labels.join(", "))
                }
            };
            // The prompt again, with the reason and the note as typed: re-rendered silently it
            // looks like the button did nothing, and a closed prompt would lose the note.
            let prompt = Prompt { intent, note, refusal: Some(&message) };
            return asking(context, filter, prompt);
        }
    }

    if outcome == ReviewOutcome::Approved {
        if let Err(refusal) = approval(
            &context.submitted,
            &context.rows,
            &context.state,
            &context.entity_proposals,
            &state.agents,
        ) {
            let message = match refusal {
                ApproveRefusal::NeedsChange { fields } => {
                    span.record("review.outcome", "needs_change");
                    tracing::info!(
                        review.needs_change = fields.len(),
                        "refused an approval with a field marked Needs change"
                    );
                    let labels: Vec<&str> = fields.iter().map(|field| member_label(field)).collect();
                    format!("{APPROVE_REFUSED_NEEDS_CHANGE} {}.", labels.join(", "))
                }
                ApproveRefusal::Undecided { count } => {
                    span.record("review.outcome", "undecided");
                    tracing::info!(review.undecided = count, "refused an approval with undecided changes");
                    APPROVE_REFUSED_UNDECIDED.to_string()
                }
                ApproveRefusal::UndecidedProposal { count } => {
                    span.record("review.outcome", "undecided_proposal");
                    tracing::info!(
                        review.undecided_proposals = count,
                        "refused an approval with an undecided proposal"
                    );
                    APPROVE_REFUSED_UNDECIDED_PROPOSAL.to_string()
                }
                ApproveRefusal::RejectedEntity(dangling) => {
                    let fields = labels_once(dangling.iter().map(|(field, _)| *field));
                    span.record("review.outcome", "dangling_reference");
                    tracing::info!(
                        review.dangling_fields = ?fields,
                        "refused an approval whose payload still references a rejected entity"
                    );
                    format!("{APPROVE_REFUSED_REJECTED_ENTITY} {}.", fields.join(", "))
                }
                ApproveRefusal::ProposalIncomplete(problems) => {
                    span.record("review.outcome", "proposal_incomplete");
                    tracing::info!(
                        review.proposal_findings = problems.len(),
                        "refused an approval keeping a proposal its form's rules refuse"
                    );
                    let lines: Vec<String> = problems
                        .into_iter()
                        .map(|problem| {
                            let entity = context
                                .agents
                                .get(&problem.entity_id)
                                .map_or(problem.entity_id.as_str(), |agent| agent.label.as_str());
                            format!("{entity}, {}", proposal_fault_message(problem.kind, problem.fault))
                        })
                        .collect();
                    format!("{APPROVE_REFUSED_PROPOSAL} {}.", lines.join("; "))
                }
                ApproveRefusal::Format(findings) => {
                    let fields = labels_once(findings.iter().map(|finding| finding.field));
                    span.record("review.outcome", "format");
                    tracing::info!(review.format_fields = ?fields, "refused an approval holding a value without its format or over its limit");
                    format!("{APPROVE_REFUSED_FORMAT} {}.", fields.join(", "))
                }
                ApproveRefusal::Unpublishable(error) => {
                    span.record("review.outcome", "unpublishable");
                    tracing::info!(error = %error, "refused an approval whose decided draft is not a publishable project");
                    format!("{APPROVE_REFUSED_UNPUBLISHABLE} {error}")
                }
            };
            return refused(context, filter, &message);
        }
    }

    let round = ReviewRound {
        id: Uuid::new_v4(),
        shortcode: context.submission.shortcode.clone(),
        submission_id: context.submission.id,
        outcome,
        note: (!note.trim().is_empty()).then(|| note.trim().to_string()),
        // The decisions as they stand on screen, snapshotted: the submission
        // row carrying them is deleted by the same transaction, so this is the
        // only remaining answer to what was accepted and what RDU put in place
        // of the depositor's values.
        review_state: match serde_json::to_string(&context.state) {
            Ok(_) if context.state.is_empty() => None,
            Ok(stored) => Some(stored),
            Err(error) => {
                span.record("review.outcome", "serialize_failed");
                tracing::error!(error = %error, "review decisions could not be serialized");
                return refused(context, filter, SAVE_REFUSED_STORAGE);
            }
        },
        submitted_payload: Some(context.submission.payload.clone()),
        actor: Some(user.id),
        at: Utc::now(),
    };

    let transition = match outcome {
        ReviewOutcome::Approved => {
            let Some(record) = approved_record(context, user, round.at) else {
                span.record("review.outcome", "serialize_failed");
                return refused(context, filter, FINISH_REFUSED_UNWRITABLE);
            };
            ReviewRoundRepository::approve(&*state.editor, context.submission.id, &record, &round).await
        }
        ReviewOutcome::ChangesRequested => {
            let Some(draft) = returned_draft(context, user, round.at) else {
                span.record("review.outcome", "serialize_failed");
                return refused(context, filter, FINISH_REFUSED_UNWRITABLE);
            };
            ReviewRoundRepository::request_changes(&*state.editor, context.submission.id, &draft, &round).await
        }
        // Reject leaves both the draft and the published metadata alone: the
        // note is what the depositor gets, and their work is still theirs to
        // resubmit.
        ReviewOutcome::Rejected | ReviewOutcome::Withdrawn => {
            ReviewRoundRepository::discard(&*state.editor, context.submission.id, &round).await
        }
    };

    match transition {
        Ok(Transition::Applied) => {
            span.record("review.outcome", outcome.as_str());
            tracing::info!(
                review.outcome = %outcome,
                submission.id = %context.submission.id,
                review.accepted = context.state.count(&context.changed_fields(), Decision::Accept),
                review.needs_change = context.state.count(&context.changed_fields(), Decision::NeedsChange),
                "finished a review round"
            );
            // The round left the queue, and this renders a page rather than redirecting.
            user.refresh_menu(state).await;
            finished(state, user, context, outcome)
        }
        // The terminal-state guard. Somebody else finished this submission
        // while the page was open, and nothing was written — which is what
        // stops a reject destroying a record already served into a pull
        // request, and a request-changes resurrecting one as a draft.
        Ok(Transition::AlreadyReviewed) => {
            span.record("review.outcome", "already_reviewed");
            tracing::info!("refused a review round on a submission somebody else had finished");
            refused(context, filter, SAVE_REFUSED_GONE)
        }
        Err(error) => {
            span.record("review.outcome", "store_failed");
            tracing::error!(error = %error, "could not record a review round");
            refused(context, filter, FINISH_REFUSED_STORAGE)
        }
    }
}

/// The prompt again, refused for want of a note: the one outcome and log line both verbs record.
fn note_required(context: &Context<'_>, filter: page::Filter, prompt: Prompt<'_>, outcome: ReviewOutcome) -> Response {
    tracing::Span::current().record("review.outcome", "note_required");
    tracing::info!(review.outcome = %outcome, "refused a review round with no note");
    asking(context, filter, prompt)
}

/// Each field's label once, in the order given.
fn labels_once(fields: impl Iterator<Item = &'static registry::Field>) -> Vec<&'static str> {
    let mut labels = Vec::new();
    for field in fields {
        if !labels.contains(&field.label) {
            labels.push(field.label);
        }
    }
    labels
}

/// The note the reviewer is working on: what this body carries, or what a
/// previous save stored.
///
/// The fallback is what makes the prompt survive being declined: the diff form
/// renders no note control, so backing out of a confirmation and opening it
/// again posts nothing under [`page::NOTE`] and would otherwise show an empty
/// box where a written reason had been.
fn working_note<'a>(context: &'a Context<'_>, body: &'a FormBody) -> &'a str {
    body.get(page::NOTE)
        .or(context.submission.reviewer_note.as_deref())
        .unwrap_or_default()
}

/// What an approval commits, as an [`ApprovedRecord`].
///
/// `None` only if the result will not serialize, which cannot happen for a
/// draft that already did.
fn approved_record(context: &Context<'_>, user: &Account, at: DateTime<Utc>) -> Option<ApprovedRecord> {
    Some(ApprovedRecord {
        id: Uuid::new_v4(),
        shortcode: context.submission.shortcode.clone(),
        payload: serde_json::to_string(&decided_draft(&context.submitted, &context.rows, &context.state)).ok()?,
        approved_by: Some(user.id),
        approved_at: at,
    })
}

/// The draft a request-changes hands back: [`returned`] over the submission, never the draft row
/// as it was.
///
/// RDU's substitutes are applied because the depositor resubmits from this draft, so one left out
/// would be lost on the next round. The decisions and notes ride on the round.
fn returned_draft(context: &Context<'_>, user: &Account, at: DateTime<Utc>) -> Option<DraftRecord> {
    Some(DraftRecord {
        shortcode: context.submission.shortcode.clone(),
        payload: serde_json::to_string(&returned(&context.submitted, &context.state)).ok()?,
        updated_by: Some(user.id),
        // The submission time, not now: a returned draft was started when the
        // depositor started it, and `created_at` is the only thing that says
        // so once the original row is overwritten.
        created_at: context.submission.submitted_at,
        updated_at: at,
    })
}

/// What a confirmation prompt renders: the verb it will perform, the note as it
/// stands, and why the last attempt was refused.
///
/// A struct rather than three more arguments, for the reason `sections`'
/// `Rendering` is one: two of the three are string-ish and one is an `Option`
/// of the same, which a positional list lets a call site scramble silently.
struct Prompt<'a> {
    intent: &'a str,
    note: &'a str,
    refusal: Option<&'a str>,
}

/// The confirmation step for a terminating action.
fn asking(context: &Context<'_>, filter: page::Filter, prompt: Prompt<'_>) -> Response {
    let rows = review_rows(context);
    let entity_rows = entity_rows(context);
    let mut view = view(context, &rows, &entity_rows, filter, prompt.refusal.map(page::Notice::Refused));
    view.confirming = Some(prompt.intent);
    view.note = prompt.note;
    (StatusCode::OK, axum::response::Html(page::region(&view).into_string())).into_response()
}

/// The round is over, so there is no submission left to diff.
fn finished(state: &EditorState, user: &Account, context: &Context<'_>, outcome: ReviewOutcome) -> Response {
    let finished = match outcome {
        ReviewOutcome::Approved => page::Finished::Approved,
        ReviewOutcome::ChangesRequested => page::Finished::ChangesRequested,
        ReviewOutcome::Rejected | ReviewOutcome::Withdrawn => page::Finished::Rejected,
    };
    // A full document, also as a write's answer: the region this surface patches is the diff,
    // and there is no diff
    // any more. Datastar matches a patch by `id`, so a body with no
    // `review-surface` in it patches nothing — a full page replaces it.
    crate::shell::render(
        state,
        &page_title(context),
        StatusCode::OK,
        Some(user),
        page::finished(context.project_name.as_deref(), context.shortcode, finished),
    )
}

/// Everything a rendering needs, once the request is known to be allowed.
struct Context<'a> {
    /// The path segment as the reader typed it, which every control posts back
    /// to.
    shortcode: &'a str,
    submission: Submission,
    /// The submission's payload, parsed.
    submitted: ProjectDraft,
    /// The published project, `None` for a local-only one.
    published: Option<ProjectDraft>,
    project_name: Option<String>,
    rows: Vec<FieldDiff>,
    state: ReviewState,
    /// The round this submission answers, `None` where it answers none or that round cannot be
    /// read. Which rows carried over is computed from it, not stored: neither it nor the payload
    /// changes while the review runs.
    answered: Option<RoundReview>,
    submitter_name: Option<String>,
    reviewer_name: Option<String>,
    /// The submission time, formatted once.
    submitted_at: String,
    /// Whether the reader is the account currently holding the submission.
    held_by_viewer: bool,
    /// This submission's own entity proposals — the entity half of the review. Restricted to
    /// [`ProposalStatus::Submitted`]: a proposal in any other status either belongs to a different
    /// submission cycle (`Draft`) or is already decided (the two terminal statuses), and neither
    /// gets a row here.
    entity_proposals: Vec<EntityProposal>,
    /// The published/proposed agent resolver, built from [`Self::entity_proposals`] — used to label
    /// an `affiliations`/`sameAs` reference inside a proposal's own rows. Never the approve gates'
    /// scope: it also resolves a proposal this round rejects.
    agents: AgentScope<'a>,
    /// Other projects (by their published shortcode) holding a live proposal for the same entity,
    /// keyed by `entity_id`. Absent for an entity nobody else has touched.
    entity_cross_project: std::collections::HashMap<String, Vec<String>>,
}

impl Context<'_> {
    fn changed_fields(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|row| row.changed())
            .map(|row| row.field.clone())
            .collect()
    }

    /// Who holds the submission while it is in review, as the page names them.
    fn holder(&self) -> Option<&str> {
        match self.submission.state {
            SubmissionState::InReview => self.reviewer_name.as_deref(),
            _ => None,
        }
    }

    fn held_by_another(&self) -> bool {
        page::held_by_another(self.holder(), self.held_by_viewer)
    }
}

/// Resolve a request, or the response that refuses it.
///
/// Shape, then the record — the same order as everywhere else in this service.
/// There is no authorization step between them here: [`Rdu`] already decided,
/// and role-based access leaves nothing per-project to check.
#[expect(
    clippy::result_large_err,
    reason = "the Err is the response the handler returns as-is, once per request"
)]
async fn context<'a>(state: &'a EditorState, user: &Account, shortcode: &'a str) -> Result<Context<'a>, Response> {
    if !is_valid_shortcode(shortcode) {
        return Err(crate::shell::not_found(state, user));
    }
    let key = normalize_shortcode(shortcode);
    let submission = match SubmissionRepository::find_by_shortcode(&*state.editor, &key).await {
        Ok(Some(submission)) => submission,
        Ok(None) => return Err(no_submission(state, user)),
        Err(error) => return Err(storage_error(state, user, SURFACE, "read this project's submission", &error)),
    };

    let submitted: ProjectDraft = match serde_json::from_str(&submission.payload) {
        Ok(draft) => draft,
        Err(error) => {
            // Not an empty draft, which is what the project form falls back to:
            // there, empty means "nothing pre-filled" and a save writes only
            // what is typed. Here it would render as the submission deleting
            // every published field, and a reviewer accepting that diff would
            // be approving a record nobody wrote.
            tracing::error!(
                error = %error,
                project.shortcode = %shortcode,
                "a stored submission payload could not be parsed"
            );
            return Err(unreadable_submission(state, user));
        }
    };

    let (review_state, parse_error) = ReviewState::parse(submission.review_state.as_deref());
    if let Some(error) = parse_error {
        tracing::error!(
            error = %error,
            project.shortcode = %shortcode,
            "a stored review state could not be parsed; the fields read as undecided"
        );
    }

    let published_raw = state.published.get(shortcode);
    let published = published_raw.map(ProjectDraft::from_raw);
    let rows = diff(published.as_ref(), &submitted);
    let answered = read_answered_round(state, &key).await;

    let names = match account_names(state, [submission.submitted_by, submission.reviewed_by]).await {
        Ok(names) => names,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read the accounts", &error)),
    };

    let created = match crate::shell::created_projects(state).await {
        Ok(created) => created,
        Err(error) => return Err(storage_error(state, user, SURFACE, "read the created projects", &error)),
    };

    // The entity half of the review: a proposed person or organisation is not a project field, so
    // it gets no row in `rows` above — it gets one of its own, built from this submission's own
    // proposals. `Draft` and the two terminal statuses are excluded: a `Draft` belongs to a
    // submission cycle that has not happened yet, and a terminal one is already decided.
    let entity_proposals: Vec<EntityProposal> =
        match EntityProposalRepository::list_for_shortcode(&*state.editor, &key).await {
            Ok(proposals) => proposals
                .into_iter()
                .filter(|proposal| proposal.status == ProposalStatus::Submitted)
                .collect(),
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

    let mut entity_cross_project: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for proposal in &entity_proposals {
        let live = match EntityProposalRepository::list_live_for_entity(&*state.editor, &proposal.entity_id).await {
            Ok(live) => live,
            Err(error) => {
                return Err(storage_error(
                    state,
                    user,
                    SURFACE,
                    "read this entity's other proposals",
                    &error,
                ))
            }
        };
        let others: Vec<String> = live
            .into_iter()
            .filter(|other| other.shortcode != key)
            .map(|other| crate::shell::project_label(state, &created, &other.shortcode, None).0)
            .collect();
        if !others.is_empty() {
            entity_cross_project.insert(proposal.entity_id.clone(), others);
        }
    }

    let agents = AgentScope::with_proposals(&state.agents, &entity_proposals);

    let (_, project_name) = crate::shell::project_label(state, &created, &key, Some(&submitted));

    Ok(Context {
        shortcode,
        submitter_name: name_of(&names, submission.submitted_by).map(str::to_string),
        reviewer_name: name_of(&names, submission.reviewed_by).map(str::to_string),
        submitted_at: crate::shell::format_instant(submission.submitted_at),
        held_by_viewer: submission.reviewed_by == Some(user.id),
        submission,
        submitted,
        published,
        project_name,
        rows,
        state: review_state,
        answered,
        entity_proposals,
        agents,
        entity_cross_project,
    })
}

/// The round the submission on `key` answers ([`crate::handlers::sections::answered_round`]). A
/// failed read is logged and answers `None`: it costs the reviewer the grouping of carried rows,
/// never the page.
async fn read_answered_round(state: &EditorState, key: &str) -> Option<RoundReview> {
    match ReviewRoundRepository::list_for_shortcode(&*state.editor, key).await {
        Ok(rounds) => crate::handlers::sections::answered_round(&rounds),
        Err(error) => {
            tracing::error!(error = %error, "could not read the project's review rounds; no row reads as carried over");
            None
        }
    }
}

/// Read every posted proposal decision, and persist the ones that changed.
///
/// A decision naming a proposal that is not on this submission is ignored, for the same reason
/// [`decisions`] ignores one naming an unchanged field: it came from a hand-built body, and
/// storing it would record something the surface can never show or undo — only `proposals` (this
/// submission's own [`ProposalStatus::Submitted`] rows) are ever looked up. Reading a value this
/// build does not know leaves the proposal undecided rather than picking one, the same argument
/// [`ProposalDecision`](editor_core::proposals::ProposalDecision)'s own `FromStr` makes for
/// [`Decision::parse`]'s.
async fn apply_entity_decisions(
    state: &EditorState,
    proposals: &mut [EntityProposal],
    body: &FormBody,
    by: Uuid,
    at: DateTime<Utc>,
) -> Result<(), RepositoryError> {
    for proposal in proposals.iter_mut() {
        let posted = body.get(&format!("{}.{}", page::ENTITY_DECISION_PREFIX, proposal.entity_id));
        let decision = posted.and_then(|value| value.parse().ok());
        if decision != proposal.decision {
            EntityProposalRepository::set_decision(&*state.editor, proposal.id, decision, Some(by), at).await?;
            proposal.decision = decision;
        }
    }
    Ok(())
}

/// A refused write, re-rendered with what was typed still in place.
fn refused(context: &Context<'_>, filter: page::Filter, message: &str) -> Response {
    region(context, filter, Some(page::Notice::Refused(message)), &Answer::SAVED, None)
}

/// The region a write's answer patches, keeping what `answer` keeps of the body, with the
/// confirmation prompt the save leaves open and its note as typed.
///
/// 200 always: Datastar processes a response body only on a 200, so a status
/// carrying the refusal would lose the message it is carrying. The outcome is
/// on the span instead, which is where alerting reads it from.
fn region(
    context: &Context<'_>,
    filter: page::Filter,
    notice: Option<page::Notice<'_>>,
    answer: &Answer<'_>,
    prompt: Option<(&str, &str)>,
) -> Response {
    let rows = review_rows(context);
    let entity_rows = entity_rows(context);
    let mut view = view(context, &rows, &entity_rows, filter, notice);
    view.posted = answer.posted;
    view.adding = answer.adding;
    view.removed = answer.removed;
    if let Some((intent, note)) = prompt {
        view.confirming = Some(intent);
        view.note = note;
    }
    (StatusCode::OK, axum::response::Html(page::region(&view).into_string())).into_response()
}

fn render_page(
    state: &EditorState,
    user: &Account,
    context: &Context<'_>,
    filter: page::Filter,
    notice: Option<page::Notice<'_>>,
) -> Response {
    let rows = review_rows(context);
    let entity_rows = entity_rows(context);
    let view = view(context, &rows, &entity_rows, filter, notice);
    crate::shell::render(state, &page_title(context), StatusCode::OK, Some(user), page::page(&view))
}

/// What a review page is called. One decision, shared by the diff, the
/// confirmation and the finished page.
fn page_title(context: &Context<'_>) -> String {
    match &context.project_name {
        Some(name) => format!("Review {name} — DaSCH Metadata Editor"),
        None => format!("Review project {} — DaSCH Metadata Editor", context.shortcode),
    }
}

/// Turn the comparison into what the page renders, adding the registry's
/// wording and whether the form has a control for the field.
///
/// A field the registry does not know keeps its member name as its label — a
/// field added to the contract without an editor change. A row labelled by its
/// raw name is far better than no row at all, which would let the change
/// through unseen.
///
/// Every top-level member a registry field names and neither side holds is appended as an
/// unchanged row, in [`registry::SECTIONS`] order, so the reviewer sees what is missing. Added here
/// and not in [`diff`]: approval, Online detection and submit's change count read the diff, and a
/// row that changes nothing must not reach them. A secondary URL a `url` array holds positionally
/// is not missing: the `url` row lists it, so it gets no row of its own.
fn review_rows<'a>(context: &'a Context<'a>) -> Vec<page::ReviewRow<'a>> {
    let answered = context.answered.as_ref();
    let changed_since = |field: &str| answered.is_some_and(|answered| answered.changed(&context.submitted, field));
    let mut rows: Vec<page::ReviewRow<'a>> = context
        .rows
        .iter()
        .map(|row| page::ReviewRow {
            field: &row.field,
            // The registry entry rather than a label and a pair of flags read
            // off it here: the page renders the depositor's own control from
            // it, so a second reading of the same table could not diverge.
            registry: registry::field(&row.field),
            published: row.published.as_ref(),
            submitted: row.submitted.as_ref(),
            substitute: context.state.substitute(&row.field),
            decision: context.state.decision(&row.field),
            note: context.state.note(&row.field),
            changed: row.changed(),
            carried: row.changed() && answered.is_some_and(|answered| answered.carries(&context.submitted, &row.field)),
            changed_since: changed_since(&row.field),
        })
        .collect();
    for id in registry::SECTIONS.iter().flat_map(|section| section.fields) {
        // A dotted id names a member inside its parent, and the diff compares parents.
        let member = id.split_once('.').map_or(*id, |(parent, _)| parent);
        if rows.iter().any(|row| row.field == member) || held_in_url(context, member) {
            continue;
        }
        rows.push(page::ReviewRow {
            changed_since: changed_since(member),
            ..page::ReviewRow::absent(member)
        });
    }
    rows
}

/// Whether `member` is the secondary URL and either side holds it in its `url` array.
fn held_in_url(context: &Context<'_>, member: &str) -> bool {
    let secondary = Some(Shape::Url(UrlSlot::Secondary));
    let held = |draft: &ProjectDraft| draft.url_slot(UrlSlot::Secondary).is_some();
    registry::field(member).is_some_and(|field| field.shape == secondary)
        && (held(&context.submitted) || context.published.as_ref().is_some_and(held))
}

/// Turn this submission's entity proposals into what the page renders.
///
/// The parsed payload is owned by the returned row rather than borrowed: nothing else here needs
/// it to outlive the call, and it is cheaper than threading a second lifetime through for it.
fn entity_rows<'a>(context: &'a Context<'a>) -> Vec<page::EntityRow<'a>> {
    let labels = crate::entity::entity_labels(
        context
            .entity_proposals
            .iter()
            .map(|proposal| (proposal.kind, proposal.entity_id.as_str())),
        Some(&context.agents),
        crate::entity::Precedence::Published,
    );
    context
        .entity_proposals
        .iter()
        .zip(labels)
        .map(|(proposal, label)| {
            let payload: Value = serde_json::from_str(&proposal.payload).unwrap_or_else(|error| {
                tracing::error!(
                    error = %error,
                    proposal.entity_id = %proposal.entity_id,
                    "a stored entity proposal payload could not be parsed"
                );
                Value::Null
            });
            page::EntityRow {
                proposal,
                label,
                payload,
                // Only a `Change` has a published side to compare against — a `New` proposal is in
                // the same position as an unpublished project.
                published: (proposal.operation == ProposalOperation::Change)
                    .then(|| context.agents.published_body(&proposal.entity_id))
                    .flatten(),
                other_projects: context
                    .entity_cross_project
                    .get(&proposal.entity_id)
                    .map_or(&[][..], Vec::as_slice),
            }
        })
        .collect()
}

fn view<'a>(
    context: &'a Context<'a>,
    rows: &'a [page::ReviewRow<'a>],
    entity_rows: &'a [page::EntityRow<'a>],
    filter: page::Filter,
    notice: Option<page::Notice<'a>>,
) -> page::ReviewView<'a> {
    page::ReviewView {
        shortcode: context.shortcode,
        submission: context.submission.id,
        project_name: context.project_name.as_deref(),
        published: context.published.is_some(),
        submitted_by: context.submitter_name.as_deref(),
        submitted_at: &context.submitted_at,
        reviewer: context.holder(),
        held_by_viewer: context.held_by_viewer,
        rows,
        entity_rows,
        filter,
        notice,
        // The two the terminating flow sets; a diff rendering carries neither.
        note: "",
        confirming: None,
        general_note_optional: field_notes_suffice(&context.rows, &context.state),
        agents: Some(&context.agents),
        posted: None,
        adding: None,
        removed: None,
    }
}

/// The names behind `ids`, for the "last editor" and "who has it" columns.
///
/// One directory call rather than one per row: the queue reads two tables and would
/// otherwise issue a lookup per submission and per draft.
async fn account_names(
    state: &EditorState,
    ids: impl IntoIterator<Item = Option<Uuid>>,
) -> Result<HashMap<Uuid, String>, editor_ports::Unavailable> {
    let mut ids: Vec<String> = ids.into_iter().flatten().map(|id| id.to_string()).collect();
    ids.sort_unstable();
    ids.dedup();
    Ok(state
        .directory
        .display_names(&ids)
        .await?
        .into_iter()
        .filter_map(|(id, name)| Some((Uuid::parse_str(&id).ok()?, name)))
        .collect())
}

/// The name behind an id, `None` for an account that has been removed.
fn name_of(names: &HashMap<Uuid, String>, id: Option<Uuid>) -> Option<&str> {
    id.and_then(|id| names.get(&id)).map(String::as_str)
}

/// No submission on this project.
///
/// A 404 with a page rather than the bare shell: a reviewer arriving from a
/// queue somebody else has already cleared has done nothing wrong, and the
/// status is still the honest one.
fn no_submission(state: &EditorState, user: &Account) -> Response {
    let content = maud::html! {
        h1 class="font-display text-2xl mb-2" { "Nothing to review" }
        p class="mb-4" { (NO_SUBMISSION) }
        p {
            a href=(editor_path!("/review")) class="underline" { "Back to the review queue" }
        }
    };
    crate::shell::render(
        state,
        "Nothing to review — DaSCH Metadata Editor",
        StatusCode::NOT_FOUND,
        Some(user),
        content,
    )
}

/// A submission whose stored payload this build cannot parse.
fn unreadable_submission(state: &EditorState, user: &Account) -> Response {
    crate::shell::render(
        state,
        "Submission unreadable — DaSCH Metadata Editor",
        StatusCode::INTERNAL_SERVER_ERROR,
        Some(user),
        deposit_shell::pages::problem::unavailable(
            "This submission's stored record could not be read, so there is nothing to compare against what is \
             published. Nothing has been changed. The service needs attention before this project can be reviewed.",
            user.viewer().menu.home(),
        ),
    )
}

const SURFACE: StorageSurface = StorageSurface {
    log: "the review surface could not reach storage",
    noun: "page",
};

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use editor_core::form::registry::SHORT_DESCRIPTION_MAX;
    use editor_core::proposals::ProposalDecision;
    use editor_core::review::{FieldReview, DECISION_PREFIX, FIELD_NOTE_PREFIX};
    use editor_ports::Group;
    use editor_store::test_support::{Faults, FaultyStore};
    use serde_json::json;
    use tower::ServiceExt;

    use super::*;
    use crate::fixtures::{
        a_session, a_user, body_string, get, location, open_test_db, post, state_over, test_app, test_state,
        with_cookie, TestState, User,
    };
    use crate::handlers::DATASTAR_REQUEST;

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

    /// An RDU account with a live session.
    async fn a_reviewer(state: &TestState, email: &str, name: &str) -> (User, String) {
        let user = a_user(state, email, name, Group::Rdu, &[]).await;
        let session = a_session(state, user.id).await;
        (user, session)
    }

    /// The body a terminating action's second post carries: the intent, the
    /// confirmation pair, the decisions and the note.
    fn finishing(intent: &str, decisions: &[(&str, &str)], note: &str) -> String {
        let mut body = format!("intent={intent}&{}=1", page::CONFIRMED);
        for (field, decision) in decisions {
            body.push_str(&format!("&{DECISION_PREFIX}.{field}={decision}"));
        }
        if !note.is_empty() {
            body.push_str(&format!("&{}={}", page::NOTE, note.replace(' ', "+")));
        }
        body
    }

    /// The one approved record for a project.
    async fn the_record(state: &EditorState, shortcode: &str) -> editor_core::records::ApprovedRecord {
        let mut records =
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, shortcode)
                .await
                .expect("read");
        assert_eq!(records.len(), 1, "exactly one approved record: {records:?}");
        records.remove(0)
    }

    /// The one round recorded for a project.
    async fn the_round(state: &EditorState, shortcode: &str) -> editor_core::records::ReviewRound {
        let mut rounds = ReviewRoundRepository::list_for_shortcode(&*state.editor, shortcode)
            .await
            .expect("read");
        assert_eq!(rounds.len(), 1, "exactly one round: {rounds:?}");
        rounds.remove(0)
    }

    #[tokio::test]
    async fn a_write_without_the_datastar_header_applies_nothing_and_returns_to_the_review() {
        let (state, _) = test_state("review-plain-post").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            post("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response).as_deref(), Some("/editor/review/0801d"));
        assert!(
            SubmissionRepository::find(&*state.editor, submission.id)
                .await
                .unwrap()
                .is_some(),
            "the submission is still waiting"
        );
        let rounds = ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .expect("read");
        assert!(rounds.is_empty(), "no round was recorded: {rounds:?}");
    }

    #[tokio::test]
    async fn the_page_after_a_decision_shows_the_queue_as_it_now_stands() {
        // The count is read before the write: without a refresh the page would still say two wait.
        let (state, _) = test_state("review-header-count").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        a_submission(&state, "0803d", None, json!({ "name": "Another Title" })).await;
        let app = test_app(&state);

        let body = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
                &session,
            )
            .await,
        )
        .await;

        assert!(body.contains("Approved"), "{body}");
        let header = body.split("<main").next().expect("a page has a header above <main>");
        assert!(header.contains("Review queue (1)"), "{header}");
    }

    #[tokio::test]
    async fn approving_creates_the_approved_record_and_clears_the_queue() {
        // The submission leaves the queue and an `approved_records`
        // row takes its place, on its way to a pull request.
        let (state, _) = test_state("review-approve").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
                &session,
            )
            .await,
        )
        .await;
        assert!(body.contains("Approved"), "{body}");

        assert_eq!(SubmissionRepository::find(&*state.editor, submission.id).await.unwrap(), None);
        let record = the_record(&state, "0801d").await;
        assert!(record.payload.contains("A New Title"), "{}", record.payload);
        let round = the_round(&state, "0801d").await;
        assert_eq!(round.outcome, ReviewOutcome::Approved);
        assert_eq!(round.submitted_payload, Some(submission.payload));
    }

    #[tokio::test]
    async fn a_field_neither_side_holds_has_a_row_and_does_not_gate_approval() {
        let (state, _) = test_state("review-empty-field").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let published = state.published.get("0801d").expect("0801d is in the corpus");
        let published = ProjectDraft::from_raw(published);
        for member in ["contactPoint", "provenance"] {
            assert!(published.get(member).is_none(), "the premise of this test: {member}");
        }
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        let contact_point = body
            .split(r#"id="review-contactPoint-label""#)
            .nth(1)
            .expect("a Contact point row in the changed-only view");
        let row_header = contact_point.split("</div>").next().unwrap_or_default();
        assert!(row_header.contains("Needed before publication"), "{body}");
        let body = body_string(as_session(&app, get("/editor/review/0801d?show=all"), &session).await).await;
        assert!(body.contains(r#"id="review-contactPoint-label""#), "{body}");
        assert!(!body.contains(r#"name="decision.contactPoint""#), "{body}");
        // `name` is a registry field the diff already holds: no second row for it.
        assert_eq!(body.matches(r#"id="review-name-label""#).count(), 1, "{body}");
        let position = |id: &str| {
            body.find(&format!(r#"id="review-{id}-label""#))
                .unwrap_or_else(|| panic!("a {id} row: {body}"))
        };
        assert!(
            position("provenance") < position("contactPoint"),
            "the appended rows keep the sections' order: {body}"
        );

        let body = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
                &session,
            )
            .await,
        )
        .await;
        assert!(body.contains("Approved"), "{body}");
        assert_eq!(the_round(&state, "0801d").await.outcome, ReviewOutcome::Approved);
    }

    #[tokio::test]
    async fn the_two_dotted_access_rights_fields_neither_side_holds_make_one_row() {
        let (state, _) = test_state("review-empty-access-rights").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        assert!(state.published.get("9999").is_none(), "the premise of this test");
        a_submission(&state, "9999", None, json!({ "name": "A brand new project" })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/9999?show=all"), &session).await).await;
        assert_eq!(body.matches(r#"id="review-accessRights-label""#).count(), 1, "{body}");
        assert!(
            body.contains(r#"id="review-accessRights-label">Access rights</strong>"#),
            "{body}"
        );
    }

    #[tokio::test]
    async fn a_secondary_url_held_in_the_url_array_gets_no_row_of_its_own() {
        let (state, _) = test_state("review-legacy-url").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let published = ProjectDraft::from_raw(state.published.get("0801d").expect("0801d is in the corpus"));
        assert!(published.get("secondaryUrl").is_none(), "the premise of this test");
        assert!(published.url_slot(UrlSlot::Secondary).is_some(), "the premise of this test");
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        a_submission(&state, "9999", None, json!({ "url": ["https://example.org/a"] })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d?show=all"), &session).await).await;
        assert!(body.contains(r#"id="review-url-label""#), "{body}");
        assert!(!body.contains(r#"id="review-secondaryUrl-label""#), "{body}");

        // An array holding the primary alone leaves the secondary missing.
        let body = body_string(as_session(&app, get("/editor/review/9999?show=all"), &session).await).await;
        assert!(body.contains(r#"id="review-secondaryUrl-label""#), "{body}");
    }

    #[tokio::test]
    async fn approving_commits_the_reviewers_substitution_and_not_the_submitted_value() {
        // Editing is permitted before acceptance. The substitute is what
        // gets committed; `submissions.payload` stayed the depositor's own
        // until the moment it was deleted, which is what lets their form show
        // them what was changed on their behalf.
        let (state, _) = test_state("review-approve-substitute").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "The depositor's title" })).await;
        let app = test_app(&state);

        // The substitute posts under the field's own name, exactly as the
        // depositor's form posts it.
        let body = format!("{}&name=RDU%27s+title", finishing(page::APPROVE, &[("name", "accept")], ""));
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let record = the_record(&state, "0801d").await;
        assert!(record.payload.contains("RDU's title"), "{}", record.payload);
        assert!(!record.payload.contains("The depositor's title"), "{}", record.payload);
        let round = the_round(&state, "0801d").await;
        let (stored, error) = ReviewState::parse(round.review_state.as_deref());
        assert!(error.is_none());
        assert_eq!(
            stored.get("name").and_then(FieldReview::substitution),
            Some(&json!("RDU's title")),
            "the round keeps the evidence"
        );
    }

    #[tokio::test]
    async fn approving_a_reverted_field_commits_the_published_value() {
        // Revert means keep what is published, so the record must carry the
        // published value — not the submitted one, and not nothing.
        let (state, _) = test_state("review-approve-revert").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let published = state.published.get("0801d").expect("0801d").name.clone();
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "revert")], "")),
            &session,
        )
        .await;

        let record = the_record(&state, "0801d").await;
        let committed: ProjectDraft = serde_json::from_str(&record.payload).unwrap();
        assert_eq!(committed.get("name").and_then(Value::as_str), Some(published.as_str()));
    }

    #[tokio::test]
    async fn reverting_a_member_the_submission_added_removes_it_again() {
        // Absent from the published side means the submission added it, so
        // reverting has to remove it. Left in place it would commit a field
        // the reviewer explicitly declined.
        let (state, _) = test_state("review-approve-revert-added").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        // `provenance` is an `Option` the file leaves out, so `from_raw`
        // strips it and the published side genuinely has no such member —
        // unlike `endDate`, which 0801d carries as the `MISSING` placeholder.
        assert!(
            state.published.get("0801d").expect("0801d").provenance.is_none(),
            "the premise: 0801d has no `provenance`"
        );
        a_submission(&state, "0801d", None, json!({ "provenance": "Added by the depositor" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(
                "/editor/review/0801d",
                &finishing(page::APPROVE, &[("provenance", "revert")], ""),
            ),
            &session,
        )
        .await;

        let committed: ProjectDraft = serde_json::from_str(&the_record(&state, "0801d").await.payload).unwrap();
        assert_eq!(committed.get("provenance"), None);
    }

    #[tokio::test]
    async fn approving_with_an_undecided_change_is_refused() {
        // Approving an undecided row commits bytes nobody looked at, which is
        // the one thing a field-by-field surface exists to prevent. "Accept all
        // remaining" makes clearing it one click, so this is never a dead end.
        let (state, _) = test_state("review-approve-undecided").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(
            &state,
            "0801d",
            None,
            json!({ "name": "A New Title", "officialName": "Another" }),
        )
        .await;
        let app = test_app(&state);

        // One decided, one not.
        let response = as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;

        assert!(
            body_string(response).await.contains("has to be decided"),
            "the reason is stated"
        );
        assert!(
            SubmissionRepository::find(&*state.editor, submission.id)
                .await
                .unwrap()
                .is_some(),
            "the submission is still in the queue"
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn an_rdu_member_can_approve_the_submission_they_made_themselves() {
        // There is no second approver for an RDU member's own submission. What
        // that means here is that nothing distinguishes their own submission
        // from anyone else's — there is no second-approver step to waive, and
        // no self-approval check to add.
        let (state, _) = test_state("review-approve-own").await;
        let (reviewer, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", Some(reviewer.id), json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;

        assert_eq!(the_round(&state, "0801d").await.actor, Some(reviewer.id));
        assert_eq!(the_record(&state, "0801d").await.approved_by, Some(reviewer.id));
    }

    #[tokio::test]
    async fn requesting_changes_returns_the_project_with_the_note_and_the_decisions() {
        // The submission becomes a draft, and both the note and the
        // per-field accepted state are retained — the latter on the round,
        // which is what layer-3's field lock reads.
        let (state, _) = test_state("review-request-changes").await;
        let (reviewer, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = body_string(
            as_session(
                &app,
                enhanced(
                    "/editor/review/0801d",
                    &finishing(page::REQUEST_CHANGES, &[("name", "accept")], "Add a German description"),
                ),
                &session,
            )
            .await,
        )
        .await;
        assert!(body.contains("Returned to the depositor"), "{body}");

        assert_eq!(SubmissionRepository::find(&*state.editor, submission.id).await.unwrap(), None);
        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the submission became a draft");
        assert!(
            draft.payload.contains("A New Title"),
            "the depositor resumes from what they sent, with nothing substituted"
        );
        assert_eq!(draft.updated_by, Some(reviewer.id));

        let round = the_round(&state, "0801d").await;
        assert_eq!(round.outcome, ReviewOutcome::ChangesRequested);
        assert_eq!(round.note.as_deref(), Some("Add a German description"));
        let (stored, _) = ReviewState::parse(round.review_state.as_deref());
        assert_eq!(stored.accepted_fields(), ["name"], "the round records the Accept");
        assert_eq!(
            round.submitted_payload,
            Some(submission.payload),
            "carry-over has something to read"
        );
    }

    const OVERVIEW: &str = "/editor/projects/0801d/sections/overview";

    /// A depositor submits `0801d` with Name and Short description changed, the reviewer accepts
    /// Name and sends Short description back, and the depositor resubmits with Short description
    /// fixed. Returns the reviewer's session.
    async fn resubmitted_after_changes(state: &TestState, app: &axum::Router) -> String {
        let depositor = a_user(state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let depositor = a_session(state, depositor.id).await;
        let (_, session) = a_reviewer(state, "rdu@x.test", "An RDU Member").await;
        let first = "name=A+New+Title&shortDescription=A+first+try&intent=submit";
        as_session(app, enhanced(OVERVIEW, first), &depositor).await;
        let mut returned = finishing(
            page::REQUEST_CHANGES,
            &[("name", "accept"), ("shortDescription", "needs_change")],
            "",
        );
        returned.push_str(&format!("&{FIELD_NOTE_PREFIX}.shortDescription=Say+what+it+is"));
        as_session(app, enhanced("/editor/review/0801d", &returned), &session).await;
        as_session(app, enhanced(OVERVIEW, "shortDescription=Fixed&intent=submit"), &depositor).await;
        assert!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_some(),
            "the fixture's resubmission should be pending"
        );
        session
    }

    #[tokio::test]
    async fn a_resubmission_shows_the_carried_accepts_apart_and_counts_only_what_moved() {
        let (state, _) = test_state("review-carried-over").await;
        let app = test_app(&state);
        let session = resubmitted_after_changes(&state, &app).await;

        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        let (stored, _) = ReviewState::parse(submission.review_state.as_deref());
        assert_eq!(stored.accepted_fields(), ["name"]);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(body.contains("1 accepted"), "{body}");
        assert!(body.contains("1 to review"), "{body}");
        let carried = body
            .split(r#"<details id="review-carried""#)
            .nth(1)
            .expect("the carried rows' disclosure");
        let (opening, inside) = carried.split_once('>').expect("a tag");
        assert!(!opening.contains("open="), "closed by default: {opening}");
        assert!(inside.contains("Accepted in the previous round (1)"), "{inside}");
        assert!(inside.contains(r#"id="review-name-label""#), "{inside}");
        assert!(!inside.contains(r#"id="review-shortDescription-label""#), "{inside}");
    }

    #[tokio::test]
    async fn only_a_row_the_depositor_changed_since_the_last_round_says_so() {
        let (state, _) = test_state("review-changed-since").await;
        let app = test_app(&state);
        let session = resubmitted_after_changes(&state, &app).await;

        let body = body_string(as_session(&app, get("/editor/review/0801d?show=all"), &session).await).await;
        assert_eq!(body.matches("Changed since the last round").count(), 1, "{body}");
        let short_description = body
            .split(r#"id="review-shortDescription-label""#)
            .nth(1)
            .expect("a Short description row");
        let header = short_description.split("</div>").next().unwrap_or_default();
        assert!(header.contains("Changed since the last round"), "{header}");
    }

    #[tokio::test]
    async fn an_unreadable_previous_round_leaves_the_page_without_carried_rows() {
        let (state, _) = test_state("review-carried-unreadable").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let returned = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: returned.shortcode.clone(),
            submission_id: returned.id,
            outcome: ReviewOutcome::ChangesRequested,
            note: Some("Fix it".to_string()),
            review_state: Some(r#"{"name":{"decision":"accept"}}"#.to_string()),
            submitted_payload: Some("{".to_string()),
            actor: None,
            at: Utc::now(),
        };
        let draft = DraftRecord {
            shortcode: returned.shortcode.clone(),
            payload: returned.payload.clone(),
            updated_by: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        ReviewRoundRepository::request_changes(&*state.editor, returned.id, &draft, &round)
            .await
            .unwrap();
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let response = as_session(&app, get("/editor/review/0801d"), &session).await;

        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains("1 to review"), "{body}");
        assert!(!body.contains("review-carried"), "{body}");
    }

    #[tokio::test]
    async fn an_autosave_posting_no_carried_row_keeps_its_accept() {
        let (state, _) = test_state("review-carried-autosave").await;
        let app = test_app(&state);
        let session = resubmitted_after_changes(&state, &app).await;

        let saved = as_session(
            &app,
            enhanced("/editor/review/0801d", &format!("{DECISION_PREFIX}.shortDescription=accept")),
            &session,
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);

        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("a pending submission");
        let (stored, _) = ReviewState::parse(submission.review_state.as_deref());
        assert_eq!(stored.accepted_fields(), ["name", "shortDescription"]);
    }

    #[tokio::test]
    async fn test_a_post_from_a_page_showing_an_earlier_submission_is_refused_and_writes_nothing() {
        let (state, _) = test_state("review-earlier-submission").await;
        let app = test_app(&state);
        let session = resubmitted_after_changes(&state, &app).await;
        let earlier = the_round(&state, "0801d").await.submission_id;
        let pending = || async {
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .expect("a pending submission")
        };
        let before = pending().await;
        let stale = format!("{}={earlier}", page::SUBMISSION);

        for (uri, body) in [
            (
                "/editor/review/0801d",
                format!("{stale}&{DECISION_PREFIX}.shortDescription=revert"),
            ),
            ("/editor/review/0801d/fields/name/add", stale.clone()),
            (
                "/editor/review/0801d",
                format!("{stale}&{}", finishing(page::APPROVE, &[("shortDescription", "accept")], "")),
            ),
        ] {
            let answer = body_string(as_session(&app, enhanced(uri, &body), &session).await).await;
            assert!(answer.contains("no longer waiting for review"), "{uri}: {answer}");
        }

        let after = pending().await;
        assert_eq!(after.review_state, before.review_state);
        assert_eq!(after.reviewed_by, before.reviewed_by, "not claimed");
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_empty(),
            "not approved"
        );

        // The id of the submission pending saves as any post does.
        let current = format!("{}={}&{DECISION_PREFIX}.shortDescription=revert", page::SUBMISSION, before.id);
        as_session(&app, enhanced("/editor/review/0801d", &current), &session).await;
        assert_ne!(pending().await.review_state, before.review_state);
    }

    #[tokio::test]
    async fn requesting_changes_returns_a_draft_holding_rdus_substitute_of_an_accepted_field() {
        let (state, _) = test_state("review-request-changes-substitute").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = format!(
            "{}&name=RDU%27s+title",
            finishing(page::REQUEST_CHANGES, &[("name", "accept")], "Add a German description")
        );
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let draft = DraftRepository::find(&*state.editor, "0801d")
            .await
            .unwrap()
            .expect("the submission became a draft");
        let payload: Value = serde_json::from_str(&draft.payload).unwrap();
        assert_eq!(payload["name"], json!("RDU's title"), "{payload}");
    }

    #[tokio::test]
    async fn rejecting_discards_the_submission_and_leaves_the_draft() {
        // A rejection discards the submission and leaves published metadata unchanged; the
        // draft is preserved, so the depositor's work is still theirs.
        let (state, _) = test_state("review-reject").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord {
                shortcode: "0801d".to_string(),
                payload: submission.payload.clone(),
                updated_by: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
        )
        .await
        .unwrap();
        let app = test_app(&state);

        let body = body_string(
            as_session(
                &app,
                enhanced(
                    "/editor/review/0801d",
                    &finishing(page::REJECT, &[], "Out of scope for this repository"),
                ),
                &session,
            )
            .await,
        )
        .await;
        assert!(body.contains("Rejected"), "{body}");

        assert_eq!(SubmissionRepository::find(&*state.editor, submission.id).await.unwrap(), None);
        assert!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap().is_some(),
            "the draft survives"
        );
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_empty(),
            "nothing was approved"
        );
        let round = the_round(&state, "0801d").await;
        assert_eq!(round.outcome, ReviewOutcome::Rejected);
        assert_eq!(round.note.as_deref(), Some("Out of scope for this repository"));
        assert_eq!(round.submitted_payload, Some(submission.payload));
    }

    #[tokio::test]
    async fn a_reject_with_no_note_is_refused() {
        // The whole rejection signal. A rejection discards the submission and
        // notifications are out of scope, so without a note the depositor's
        // work vanishes with nothing whatever saying why.
        let (state, _) = test_state("review-reject-no-note").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        for note in ["", "   "] {
            let body = format!("intent={}&{}=1&{}={note}", page::REJECT, page::CONFIRMED, page::NOTE);
            let response = as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;
            let rendered = body_string(response).await;
            assert!(rendered.contains("only thing the depositor will see"), "{rendered}");
            assert!(
                SubmissionRepository::find(&*state.editor, submission.id)
                    .await
                    .unwrap()
                    .is_some(),
                "nothing was discarded for note {note:?}"
            );
        }
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_request_changes_with_no_note_is_refused() {
        // With no field marked Needs change, the general note is all that tells the depositor what
        // to do: a returned draft with no note is a form they cannot act on.
        let (state, _) = test_state("review-changes-no-note").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        // Every field decided and none marked Needs change, so only the general note can carry it.
        let body = finishing(page::REQUEST_CHANGES, &[("name", "accept")], "");
        let rendered = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;
        assert!(rendered.contains("with no field marked Needs change"), "{rendered}");

        assert!(SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .is_some());
        assert_eq!(
            DraftRepository::find(&*state.editor, "0801d").await.unwrap(),
            None,
            "no draft was written"
        );
    }

    #[tokio::test]
    async fn approving_with_a_needs_change_field_is_refused_naming_it() {
        let (state, _) = test_state("review-approve-needs-change").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = finishing(page::APPROVE, &[("name", "needs_change")], "");
        let rendered = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;

        assert!(
            rendered.contains("marked Needs change, so this cannot be approved"),
            "{rendered}"
        );
        assert!(rendered.contains("Fields: Name."), "{rendered}");
        assert!(SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .is_some());
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_request_changes_with_field_notes_and_no_general_note_writes_the_round_with_the_notes() {
        let (state, _) = test_state("review-changes-field-notes").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = format!(
            "{}&{FIELD_NOTE_PREFIX}.name=Spell+it+as+on+the+grant.",
            finishing(page::REQUEST_CHANGES, &[("name", "needs_change")], "")
        );
        let rendered = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;
        assert!(rendered.contains("Returned to the depositor"), "{rendered}");

        let round = the_round(&state, "0801d").await;
        assert_eq!(round.outcome, ReviewOutcome::ChangesRequested);
        assert_eq!(round.note, None);
        let (snapshot, _) = ReviewState::parse(round.review_state.as_deref());
        assert_eq!(snapshot.decision("name"), Some(Decision::NeedsChange));
        assert_eq!(snapshot.note("name"), Some("Spell it as on the grant."));
    }

    #[tokio::test]
    async fn a_request_changes_is_refused_while_a_change_is_undecided_and_keeps_the_note() {
        let (state, _) = test_state("review-changes-undecided").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = finishing(page::REQUEST_CHANGES, &[("name", "")], "Add a German description");
        let rendered = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;

        assert!(
            rendered.contains("Every change has to be decided before the project goes back"),
            "{rendered}"
        );
        assert!(rendered.contains("Add a German description"), "{rendered}");
        assert!(SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .is_some());
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_request_changes_returning_an_accepted_blank_required_field_is_refused_naming_it() {
        let (state, _) = test_state("review-changes-accepted-blank").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = format!(
            "{}&name=",
            finishing(page::REQUEST_CHANGES, &[("name", "accept")], "Add a German description")
        );
        let rendered = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;

        assert!(rendered.contains("could neither fix it nor submit again"), "{rendered}");
        assert!(rendered.contains("Fields: Name."), "{rendered}");
        assert!(rendered.contains("Add a German description"), "{rendered}");
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_request_changes_names_the_needs_change_field_without_a_note() {
        let (state, _) = test_state("review-changes-unnoted").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = finishing(page::REQUEST_CHANGES, &[("name", "needs_change")], "");
        let rendered = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;

        assert!(rendered.contains("Without a note: Name."), "{rendered}");
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_note_survives_backing_out_of_the_confirmation() {
        // Declining a confirmation posts a save, and the diff form
        // renders no note control — so without the working copy on the
        // submission, a carefully written rejection reason is gone and has to
        // be typed again from memory.
        let (state, _) = test_state("review-note-survives").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        // Open the reject prompt and type a reason, then decline: "Not now" is a save.
        let typed = format!("intent={}&{}=Out+of+scope", page::REJECT, page::NOTE);
        as_session(&app, enhanced("/editor/review/0801d", &typed), &session).await;
        let declined = format!(
            "intent={}&{}={}&{}=Out+of+scope",
            page::NOT_NOW,
            page::PROMPT,
            page::REJECT,
            page::NOTE
        );
        let closed = body_string(as_session(&app, enhanced("/editor/review/0801d", &declined), &session).await).await;
        assert!(!closed.contains("Yes, reject"), "Not now closes the prompt: {closed}");

        let stored = SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.reviewer_note.as_deref(), Some("Out of scope"));

        // Re-opening the prompt shows it back.
        let reopened = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d", &format!("intent={}", page::REJECT)),
                &session,
            )
            .await,
        )
        .await;
        assert!(reopened.contains("Out of scope"), "{reopened}");
    }

    #[tokio::test]
    async fn a_save_carrying_an_open_prompts_intent_re_renders_that_prompt() {
        // An autosave or Enter's save fires while a prompt is open. Answered without the prompt,
        // the region's morph would close it under the reviewer and drop the note being typed.
        let (state, _) = test_state("review-save-keeps-prompt").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        for (intent, expected) in [
            (page::APPROVE, "Yes, approve"),
            (page::REQUEST_CHANGES, "Yes, request changes"),
            (page::REJECT, "Yes, reject"),
        ] {
            let body = format!(
                "{}={intent}&{}=1&{DECISION_PREFIX}.name=accept&{}=Half+a+reason",
                page::PROMPT,
                page::CONFIRMED,
                page::NOTE
            );
            let region = body_string(as_session(&app, enhanced("/editor/review/0801d", &body), &session).await).await;
            assert!(region.contains(expected), "{intent}: {region}");
            if intent != page::APPROVE {
                assert!(region.contains(">Half a reason</textarea>"), "{intent}: {region}");
            }
        }
        assert_eq!(
            stored_review_state(&state, "0801d").await.decision("name"),
            Some(Decision::Accept),
            "the save was stored, not taken for the confirmed action"
        );

        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());

        // A value that names no prompt renders none.
        let bogus = format!("{}=claim", page::PROMPT);
        let region = body_string(as_session(&app, enhanced("/editor/review/0801d", &bogus), &session).await).await;
        assert!(!region.contains("Yes, "), "{region}");
    }

    #[tokio::test]
    async fn a_save_from_the_diff_form_does_not_clear_a_stored_note() {
        // The diff form renders no note control, so an ordinary "Save review
        // decisions" posts nothing under `note`. Read as an empty note that
        // would erase the stored one on every save.
        let (state, _) = test_state("review-note-not-cleared").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);
        let typed = format!("intent={}&{}=Out+of+scope", page::REJECT, page::NOTE);
        as_session(&app, enhanced("/editor/review/0801d", &typed), &session).await;
        as_session(
            &app,
            enhanced("/editor/review/0801d", &format!("{}=Out+of+scope", page::NOTE)),
            &session,
        )
        .await;

        // A save carrying decisions and no note at all.
        let body = format!("intent={}&{}.name=accept", page::SAVE, DECISION_PREFIX);
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let stored = SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.reviewer_note.as_deref(), Some("Out of scope"));
    }

    #[tokio::test]
    async fn the_round_takes_the_stored_note_when_the_confirming_body_carries_none() {
        // The reviewer typed a reason, backed out, came back and confirmed from
        // a page whose control was pre-filled from storage. If only the body
        // counted, the note requirement would refuse them — or worse, record a
        // round with no note at all.
        let (state, _) = test_state("review-note-from-storage").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);
        let stored_note = format!("{}=Out+of+scope", page::NOTE);
        as_session(&app, enhanced("/editor/review/0801d", &stored_note), &session).await;

        // Confirming with no note in the body at all.
        let body = format!("intent={}&{}=1", page::REJECT, page::CONFIRMED);
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        assert_eq!(the_round(&state, "0801d").await.note.as_deref(), Some("Out of scope"));
    }

    #[tokio::test]
    async fn a_terminating_action_asks_before_it_writes() {
        // All three are irreversible from this surface — the submission row is
        // gone whichever is chosen — so each asks once. The first post renders
        // the prompt and writes nothing.
        let (state, _) = test_state("review-confirm").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        for (intent, expected) in [
            (page::APPROVE, "Yes, approve"),
            (page::REQUEST_CHANGES, "Yes, request changes"),
            (page::REJECT, "Yes, reject"),
        ] {
            let body = body_string(
                as_session(&app, enhanced("/editor/review/0801d", &format!("intent={intent}")), &session).await,
            )
            .await;
            assert!(body.contains(expected), "{intent}: {body}");
            assert!(
                SubmissionRepository::find(&*state.editor, submission.id)
                    .await
                    .unwrap()
                    .is_some(),
                "{intent} wrote something on the first post"
            );
        }
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_terminating_action_on_an_already_finished_submission_is_reported() {
        // The terminal-state guard, at the surface it is reached through. Two
        // reviewers hold the page open: the second must not destroy a record
        // the approved-records endpoint has already served into a pull request, nor
        // resurrect one as a draft.
        for intent in [page::APPROVE, page::REQUEST_CHANGES, page::REJECT] {
            let (state, _) = test_state(&format!("review-race-{intent}")).await;
            let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
            a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
            let app = test_app(&state);

            // The first reviewer approves.
            as_session(
                &app,
                enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
                &session,
            )
            .await;

            // The second acts on a page rendered before that.
            let response = as_session(
                &app,
                enhanced("/editor/review/0801d", &finishing(intent, &[("name", "accept")], "Too late")),
                &session,
            )
            .await;

            // The submission is gone, so the request never gets past resolving
            // it: the surface says there is nothing to review rather than
            // inventing a second round.
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{intent}");
            assert!(body_string(response).await.contains("Nothing to review"), "{intent}");
            let rounds = ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
                .await
                .unwrap();
            assert_eq!(rounds.len(), 1, "{intent}: exactly the first round");
            assert_eq!(rounds[0].outcome, ReviewOutcome::Approved, "{intent}");
            assert_eq!(
                editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                    .await
                    .unwrap()
                    .len(),
                1,
                "{intent}: no second record"
            );
            assert_eq!(DraftRepository::find(&*state.editor, "0801d").await.unwrap(), None, "{intent}");
        }
    }

    #[tokio::test]
    async fn an_autosave_after_the_round_ended_creates_no_submission() {
        // A debounced autosave can land after another reviewer finished the round. It must not
        // bring the submission back.
        let (state, _) = test_state("review-late-autosave").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);
        as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;

        let autosave = format!("{DECISION_PREFIX}.name=revert&name=A+Late+Title");
        let response = as_session(&app, enhanced("/editor/review/0801d", &autosave), &session).await;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(body_string(response).await.contains("Nothing to review"));
        assert_eq!(
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d").await.unwrap(),
            None,
            "no submission row was recreated"
        );
        assert_eq!(the_round(&state, "0801d").await.outcome, ReviewOutcome::Approved);
    }

    #[tokio::test]
    async fn a_terminating_action_refused_by_storage_leaves_the_submission_in_the_queue() {
        // Nothing partial: the three writes are one transaction, so a failure
        // leaves the submission exactly where it was and says so.
        let db = open_test_db("review-finish-storage").await;
        let sound = state_over(db.editor.clone());
        let (_, session) = a_reviewer(&sound, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&sound, "0801d", None, json!({ "name": "A New Title" })).await;
        let faulty = sound.with_store(std::sync::Arc::new(FaultyStore::new(
            db.editor.clone(),
            Faults { review_transition: true, ..Faults::default() },
        )));
        let app = test_app(&faulty);

        let response = as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;

        assert!(
            body_string(response).await.contains("still in the queue"),
            "the reason is stated"
        );
        assert!(SubmissionRepository::find(&*db.editor, submission.id).await.unwrap().is_some());
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*db.editor, "0801d")
                .await
                .unwrap()
                .is_empty()
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*db.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_terminating_action_uses_the_decisions_on_screen_not_the_ones_last_saved() {
        // The controls sit inside the diff form, so the decisions post with the
        // action. Read from storage instead, approving straight after deciding
        // a row would commit the previous state — a difference nothing on the
        // page would explain.
        let (state, _) = test_state("review-finish-unsaved").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        assert_eq!(submission.review_state, None, "the premise: nothing was saved");
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "revert")], "")),
            &session,
        )
        .await;

        // A revert that was never saved still decided the outcome.
        let published = state.published.get("0801d").expect("0801d").name.clone();
        let committed: ProjectDraft = serde_json::from_str(&the_record(&state, "0801d").await.payload).unwrap();
        assert_eq!(committed.get("name").and_then(Value::as_str), Some(published.as_str()));
    }

    #[tokio::test]
    async fn a_depositor_cannot_finish_a_review_round() {
        // The `Rdu` extractor closes every handler here, so this is the 403
        // page rather than a refusal message. Asserted on the write, not only
        // on the render: the extractor runs before the body is read.
        let (state, _) = test_state("review-finish-depositor").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        let submission = a_submission(&state, "0801d", Some(user.id), json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .is_some());
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn an_unknown_intent_saves_rather_than_finishing_the_round() {
        // Every terminating action is irreversible; a save is not. A body
        // naming a verb this build does not know has to take the recoverable
        // branch.
        let (state, _) = test_state("review-unknown-intent").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let body = format!("intent=publish&{}=1&{}.name=accept", page::CONFIRMED, DECISION_PREFIX);
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let stored = SubmissionRepository::find(&*state.editor, submission.id)
            .await
            .unwrap()
            .expect("the submission is still in the queue");
        assert_eq!(
            stored.state,
            SubmissionState::InReview,
            "it was claimed and saved, not finished"
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    /// A pending submission whose payload is the published project with
    /// `changes` applied on top, so the diff is exactly `changes`.
    async fn a_submission(state: &EditorState, shortcode: &str, author: Option<Uuid>, changes: Value) -> Submission {
        let mut draft = state.published.get(shortcode).map(ProjectDraft::from_raw).unwrap_or_default();
        for (field, value) in changes.as_object().expect("an object of changes") {
            draft.set(field, value.clone());
        }
        let submission = Submission {
            id: Uuid::new_v4(),
            shortcode: normalize_shortcode(shortcode),
            payload: serde_json::to_string(&draft).expect("a draft serializes"),
            state: SubmissionState::Submitted,
            submitted_by: author,
            submitted_at: Utc::now(),
            reviewed_by: None,
            reviewed_at: None,
            reviewer_note: None,
            review_state: None,
        };
        SubmissionRepository::create(&*state.editor, &submission)
            .await
            .expect("the submission should store");
        submission
    }

    async fn stored_review_state(state: &EditorState, shortcode: &str) -> ReviewState {
        let submission = SubmissionRepository::find_by_shortcode(&*state.editor, &normalize_shortcode(shortcode))
            .await
            .expect("the lookup should succeed")
            .expect("the submission should still be there");
        ReviewState::parse(submission.review_state.as_deref()).0
    }

    /// A `Submitted` proposal for a new person on `shortcode`, allocated one past the committed
    /// corpus's own highest id — never a published id, which matters here: `AgentScope` resolves
    /// the *published* entry first for an id both sides hold, so a colliding allocation would
    /// make the referential-integrity gate see an unrelated published person and never fire.
    async fn a_person_proposal(state: &EditorState, shortcode: &str) -> EntityProposal {
        let published_floor = state.agents.highest_id_number(editor_core::proposals::ProposalKind::Person);
        let proposal = EntityProposal {
            id: Uuid::new_v4(),
            shortcode: shortcode.to_string(),
            entity_id: String::new(),
            kind: editor_core::proposals::ProposalKind::Person,
            operation: ProposalOperation::New,
            payload: serde_json::to_string(
                &json!({"givenNames": ["Ada"], "familyNames": ["Lovelace"], "jobTitles": []}),
            )
            .expect("a payload serializes"),
            status: ProposalStatus::Submitted,
            decision: None,
            proposed_by: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            decided_by: None,
            decided_at: None,
            retired_at: None,
        };
        EntityProposalRepository::create_new(&*state.editor, &proposal, published_floor)
            .await
            .expect("a proposal should store")
    }

    #[tokio::test]
    async fn a_depositor_cannot_reach_the_review_surfaces() {
        // Review access is role-based. The `Rdu` extractor is what performs the
        // check, so a handler that omits it is visibly public.
        let (state, _) = test_state("review-depositor").await;
        let user = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let session = a_session(&state, user.id).await;
        a_submission(&state, "0801d", Some(user.id), json!({})).await;
        let app = test_app(&state);

        for uri in ["/editor/review", "/editor/review/0801d"] {
            let response = as_session(&app, get(uri), &session).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{uri}");
        }
    }

    #[tokio::test]
    async fn the_queue_lists_every_pending_submission_oldest_first() {
        // Oldest first, and every RDU member sees every pending submission —
        // neither account below is assigned to either project.
        let (state, _) = test_state("review-queue-order").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let author = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &[]).await;
        let mut first = a_submission(&state, "0801d", Some(author.id), json!({ "name": "New" })).await;
        let second = a_submission(&state, "080C", Some(author.id), json!({ "name": "Other" })).await;
        // Push the first one into the past, so the order is not the insert
        // order by accident.
        first.submitted_at = Utc::now() - chrono::Duration::hours(3);
        SubmissionRepository::update(&*state.editor, &first).await.unwrap();
        let _ = second;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        let first_at = body.find("0801d").expect("the older submission is listed");
        let second_at = body.find("080C").expect("the newer submission is listed");
        assert!(first_at < second_at, "oldest first: {body}");
        assert!(body.contains("A Depositor"), "{body}");
    }

    #[tokio::test]
    async fn the_queue_names_the_project_and_shows_its_published_shortcode() {
        // `submissions.shortcode` is folded, and the published set mixes `080C`
        // with `0801a` — a queue rendering the stored key would show a
        // shortcode that appears in no file name.
        let (state, _) = test_state("review-queue-shortcode").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "080C", None, json!({ "name": "New" })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("080C"), "{body}");
        assert!(!body.contains(">080c<"), "{body}");
    }

    /// Register `08AB` "Basler Fotoarchiv" with its seeded draft, as `/editor/projects/new` does.
    async fn a_created_project(state: &EditorState) -> ProjectDraft {
        let seed = editor_core::creation::seed("08AB", "Basler Fotoarchiv");
        editor_core::repository::CreatedProjectRepository::create(
            &*state.editor,
            &editor_core::records::CreatedProject {
                shortcode: "08ab".to_string(),
                name: "Basler Fotoarchiv".to_string(),
                created_by: None,
                created_at: Utc::now(),
            },
            &DraftRecord {
                shortcode: "08ab".to_string(),
                payload: serde_json::to_string(&seed).unwrap(),
                updated_by: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
        )
        .await
        .unwrap();
        seed
    }

    #[tokio::test]
    async fn the_queue_and_the_review_page_name_a_created_project_from_its_registration() {
        // The published set does not carry a created project, so it alone would leave the row
        // nameless and spelled with the folded key.
        let (state, _) = test_state("review-queue-created").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let app = test_app(&state);
        let seed = a_created_project(&state).await;

        let drafts = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(drafts.contains("Basler Fotoarchiv"), "the draft row is named: {drafts}");
        assert!(drafts.contains(">08AB<"), "{drafts}");

        let submission = Submission {
            id: Uuid::new_v4(),
            shortcode: "08ab".to_string(),
            payload: serde_json::to_string(&seed).unwrap(),
            state: SubmissionState::Submitted,
            submitted_by: None,
            submitted_at: Utc::now(),
            reviewed_by: None,
            reviewed_at: None,
            reviewer_note: None,
            review_state: None,
        };
        SubmissionRepository::create(&*state.editor, &submission).await.unwrap();
        DraftRepository::delete(&*state.editor, "08ab").await.unwrap();

        let pending = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(pending.contains("Basler Fotoarchiv"), "the pending row is named: {pending}");
        assert!(pending.contains(">08AB<"), "{pending}");
        assert!(!pending.contains(">08ab<"), "{pending}");

        let page = body_string(as_session(&app, get("/editor/review/08AB"), &session).await).await;
        assert!(page.contains("Review Basler Fotoarchiv"), "the heading names it: {page}");
    }

    async fn a_draft(state: &EditorState, shortcode: &str, updated_at: DateTime<Utc>) {
        DraftRepository::upsert(
            &*state.editor,
            &DraftRecord {
                shortcode: shortcode.to_string(),
                payload: "{}".to_string(),
                updated_by: None,
                created_at: updated_at,
                updated_at,
            },
        )
        .await
        .unwrap();
    }

    /// As the handler's approval: the submission is deleted, the draft stays.
    async fn approved_at(state: &EditorState, shortcode: &str, at: DateTime<Utc>) {
        let submission = a_submission(state, shortcode, None, json!({ "name": "New" })).await;
        let record = ApprovedRecord {
            id: Uuid::new_v4(),
            shortcode: submission.shortcode.clone(),
            payload: submission.payload.clone(),
            approved_by: None,
            approved_at: at,
        };
        let round = ReviewRound {
            id: Uuid::new_v4(),
            shortcode: submission.shortcode.clone(),
            submission_id: submission.id,
            outcome: ReviewOutcome::Approved,
            note: None,
            review_state: None,
            submitted_payload: Some(submission.payload.clone()),
            actor: None,
            at,
        };
        ReviewRoundRepository::approve(&*state.editor, submission.id, &record, &round)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn the_queue_shows_a_draft_nobody_has_submitted() {
        // The reviewer account is assigned no projects.
        let (state, _) = test_state("review-queue-drafts").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_draft(&state, "0801d", Utc::now()).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("Drafts in progress"), "{body}");
        assert!(body.contains(r#"href="/editor/projects/0801d""#), "{body}");
        assert!(!body.contains("No drafts are in progress."), "{body}");
    }

    #[tokio::test]
    async fn a_submitted_project_is_not_listed_as_a_draft() {
        // Submitting keeps the draft row.
        let (state, _) = test_state("review-queue-submitted-draft").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_draft(&state, "0801d", Utc::now()).await;
        a_submission(&state, "0801d", None, json!({ "name": "New" })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("No drafts are in progress."), "{body}");
    }

    #[tokio::test]
    async fn an_approved_project_is_not_listed_as_a_draft_until_it_is_edited_again() {
        let (state, _) = test_state("review-queue-approved-draft").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let approved = Utc::now() - chrono::Duration::hours(1);
        a_draft(&state, "0801d", approved - chrono::Duration::minutes(5)).await;
        approved_at(&state, "0801d", approved).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("No drafts are in progress."), "{body}");

        a_draft(&state, "0801d", approved + chrono::Duration::minutes(5)).await;

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(!body.contains("No drafts are in progress."), "{body}");
        assert!(body.contains(r#"href="/editor/projects/0801d""#), "{body}");
    }

    #[tokio::test]
    async fn a_draft_stored_unfolded_is_matched_to_its_folded_approval_and_submission() {
        // `drafts.shortcode` keeps the published case (`080C`); submissions and review rounds are
        // keyed on the folded form.
        let (state, _) = test_state("review-queue-unfolded-draft").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let approved = Utc::now() - chrono::Duration::hours(1);
        a_draft(&state, "080C", approved - chrono::Duration::minutes(5)).await;
        approved_at(&state, "080C", approved).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("No drafts are in progress."), "{body}");

        let (state, _) = test_state("review-queue-unfolded-submitted").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_draft(&state, "080C", Utc::now()).await;
        a_submission(&state, "080C", None, json!({ "name": "New" })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("No drafts are in progress."), "{body}");
    }

    #[tokio::test]
    async fn a_rounds_read_failure_keeps_the_draft_listed_and_the_queue_up() {
        let db = open_test_db("review-queue-rounds-fault").await;
        let sound = state_over(db.editor.clone());
        let (_, session) = a_reviewer(&sound, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&sound, "0802a", None, json!({ "name": "New" })).await;
        a_draft(&sound, "0801d", Utc::now()).await;
        let faulty = sound.with_store(std::sync::Arc::new(FaultyStore::new(
            db.editor.clone(),
            Faults { review_rounds_list: true, ..Faults::default() },
        )));
        let app = test_app(&faulty);

        let response = as_session(&app, get("/editor/review"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains("Pending submissions"), "{body}");
        assert!(body.contains(r#"href="/editor/projects/0802a""#), "{body}");
        assert!(body.contains(r#"href="/editor/projects/0801d""#), "{body}");
        assert!(!body.contains("No drafts are in progress."), "{body}");
    }

    #[tokio::test]
    async fn an_approved_record_is_not_a_queue_entry() {
        // It is waiting for release, not for a
        // reviewer, so a row here would be an entry nobody can clear.
        let (state, _) = test_state("review-queue-approved").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let mut submission = a_submission(&state, "0801d", None, json!({ "name": "New" })).await;
        submission.state = SubmissionState::Approved;
        SubmissionRepository::update(&*state.editor, &submission).await.unwrap();
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review"), &session).await).await;
        assert!(body.contains("No submissions are waiting for review"), "{body}");
    }

    #[tokio::test]
    async fn the_diff_shows_only_the_fields_the_submission_changes() {
        let (state, _) = test_state("review-diff").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        // Read off the corpus rather than spelled here: a fixture name that
        // drifts from the committed file makes this test pass on a value the
        // page never rendered.
        let published = state.published.get("0801d").expect("0801d is in the corpus").name.clone();
        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(body.contains("A new name"), "{body}");
        assert!(body.contains(&published), "the published value is shown beside it: {body}");
        assert!(body.contains(r#"name="decision.name""#), "{body}");
        // `shortDescription` is unchanged, so it carries no decision control.
        assert!(!body.contains(r#"name="decision.shortDescription""#), "{body}");
    }

    #[tokio::test]
    async fn a_project_with_no_published_counterpart_offers_no_revert() {
        // A local-only project. Revert means keeping the published
        // value, and there is none — the choice would silently unset a field
        // the contract requires.
        let (state, _) = test_state("review-unpublished").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        assert!(state.published.get("9999").is_none(), "the premise of this test");
        a_submission(&state, "9999", None, json!({ "name": "A brand new project" })).await;
        let app = test_app(&state);

        let response = as_session(&app, get("/editor/review/9999"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains("Nothing published to compare against"), "{body}");
        assert!(!body.contains(">Published</p>"), "{body}");
        assert!(body.contains(r#"value="accept""#), "{body}");
        assert!(!body.contains(r#"value="revert""#), "{body}");
    }

    #[tokio::test]
    async fn a_project_with_no_pending_submission_says_so_with_a_way_back() {
        // A reviewer arriving from a queue somebody else has already cleared
        // has done nothing wrong; the status is still the honest one.
        let (state, _) = test_state("review-missing").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let app = test_app(&state);

        let response = as_session(&app, get("/editor/review/0801d"), &session).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = body_string(response).await;
        assert!(body.contains("Nothing to review"), "{body}");
        assert!(body.contains(r#"href="/editor/review""#), "{body}");
    }

    #[tokio::test]
    async fn a_path_that_could_never_name_a_project_is_a_404() {
        let (state, _) = test_state("review-shape").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let app = test_app(&state);

        for uri in ["/editor/review/not%20a%20code", "/editor/review/a-b"] {
            let response = as_session(&app, get(uri), &session).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[tokio::test]
    async fn claiming_a_submission_records_who_has_it() {
        // The concurrency answer: no lock, but who last touched it is visible.
        // This is also the only producer of `SubmissionState::InReview`, which
        // the project form already reads as a reason to lock the depositor out.
        let (state, _) = test_state("review-claim").await;
        let (reviewer, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "New" })).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced("/editor/review/0801d", "intent=claim"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);

        let stored = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.state, SubmissionState::InReview);
        assert_eq!(stored.reviewed_by, Some(reviewer.id));
    }

    #[tokio::test]
    async fn starting_a_review_from_the_queue_claims_it_and_opens_the_review() {
        // The queue has no region to patch, so its control's answer is the review page itself.
        let (state, _) = test_state("review-open").await;
        let (reviewer, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "New" })).await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced("/editor/review/0801d", "intent=open"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/javascript");
        assert_eq!(body_string(response).await, r#"window.location.assign("/editor/review/0801d")"#);

        let stored = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.state, SubmissionState::InReview);
        assert_eq!(stored.reviewed_by, Some(reviewer.id));
    }

    #[tokio::test]
    async fn a_refused_open_from_the_queue_still_lands_on_the_review_page() {
        // The queue has no region to patch, so a refusal answered as one would
        // be dropped and the button would seem to do nothing. The review page
        // shows the real state instead.
        let (state, _) = test_state("review-open-gone").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let app = test_app(&state);

        let response = as_session(&app, enhanced("/editor/review/0801d", "intent=open"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/javascript");
        assert_eq!(body_string(response).await, r#"window.location.assign("/editor/review/0801d")"#);
    }

    #[tokio::test]
    async fn an_open_that_could_not_be_stored_still_lands_on_the_review_page() {
        let db = open_test_db("review-open-fails").await;
        let sound = state_over(db.editor.clone());
        let faulty = sound.with_store(std::sync::Arc::new(FaultyStore::new(
            db.editor.clone(),
            Faults { submission_update: true, ..Faults::default() },
        )));
        let (_, session) = a_reviewer(&sound, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&sound, "0801d", None, json!({ "name": "New" })).await;

        let response = as_session(&test_app(&faulty), enhanced("/editor/review/0801d", "intent=open"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/javascript");
        assert_eq!(body_string(response).await, r#"window.location.assign("/editor/review/0801d")"#);

        let stored = SubmissionRepository::find_by_shortcode(&*sound.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.reviewed_by, None, "nothing was written");
    }

    #[tokio::test]
    async fn a_second_reviewer_is_told_who_has_it_and_can_take_it_over() {
        let (state, _) = test_state("review-takeover").await;
        let (_, first) = a_reviewer(&state, "one@dasch.swiss", "First Reviewer").await;
        let (second_user, second) = a_reviewer(&state, "two@dasch.swiss", "Second Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "New" })).await;
        let app = test_app(&state);

        as_session(&app, enhanced("/editor/review/0801d", "intent=claim"), &first).await;
        let body = body_string(as_session(&app, get("/editor/review/0801d"), &second).await).await;
        assert!(body.contains("First Reviewer picked this submission up"), "{body}");
        assert!(body.contains("Take over the review"), "{body}");

        as_session(&app, enhanced("/editor/review/0801d", "intent=claim"), &second).await;
        let stored = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.reviewed_by, Some(second_user.id));
    }

    #[tokio::test]
    async fn an_autosave_from_a_reviewer_who_does_not_hold_it_writes_nothing_and_enter_still_saves() {
        let (state, _) = test_state("review-autosave-held").await;
        let (_, first) = a_reviewer(&state, "one@dasch.swiss", "First Reviewer").await;
        let (second_user, second) = a_reviewer(&state, "two@dasch.swiss", "Second Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "New" })).await;
        let app = test_app(&state);
        as_session(&app, enhanced("/editor/review/0801d", "intent=claim"), &first).await;
        as_session(&app, enhanced("/editor/review/0801d", "intent=claim"), &second).await;
        let stored = || async {
            SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .unwrap()
        };

        let body =
            body_string(as_session(&app, enhanced("/editor/review/0801d", "decision.name=accept"), &first).await).await;
        assert!(body.contains("Not saved: another reviewer has this submission now."), "{body}");
        assert!(body.contains("Second Reviewer picked this submission up"), "{body}");
        let after = stored().await;
        assert_eq!(after.reviewed_by, Some(second_user.id), "the holder keeps it");
        assert_eq!(after.review_state, None, "nothing was written");

        as_session(
            &app,
            enhanced("/editor/review/0801d", "intent=save&decision.name=accept"),
            &first,
        )
        .await;
        let after = stored().await;
        assert_ne!(after.reviewed_by, Some(second_user.id), "Enter's save claims it");
        assert_eq!(
            ReviewState::parse(after.review_state.as_deref()).0.decision("name"),
            Some(Decision::Accept)
        );
    }

    #[tokio::test]
    async fn a_claim_that_could_not_be_stored_does_not_render_as_though_it_had() {
        // The failure the concurrency story turns on. Nothing was written, so
        // the reader does not hold the submission — a page that named them as
        // the reviewer would also suppress the take-over banner, telling them
        // the opposite of what the database says at exactly the moment it
        // matters.
        let db = open_test_db("review-claim-fails").await;
        let sound = state_over(db.editor.clone());
        let faulty = sound.with_store(std::sync::Arc::new(FaultyStore::new(
            db.editor.clone(),
            Faults { submission_update: true, ..Faults::default() },
        )));
        let (holder, holder_session) = a_reviewer(&sound, "one@dasch.swiss", "First Reviewer").await;
        let (_, session) = a_reviewer(&sound, "two@dasch.swiss", "Second Reviewer").await;
        a_submission(&sound, "0801d", None, json!({ "name": "A new name" })).await;
        as_session(
            &test_app(&sound),
            enhanced("/editor/review/0801d", "intent=claim"),
            &holder_session,
        )
        .await;

        let body = body_string(
            as_session(&test_app(&faulty), enhanced("/editor/review/0801d", "intent=claim"), &session).await,
        )
        .await;
        assert!(body.contains("could not be saved"), "the refusal is reported: {body}");
        assert!(
            body.contains("First Reviewer picked this submission up"),
            "the holder is still named: {body}"
        );
        assert!(body.contains("Take over the review"), "{body}");

        let after = SubmissionRepository::find_by_shortcode(&*sound.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.reviewed_by, Some(holder.id), "nothing was written");
    }

    #[tokio::test]
    async fn a_revert_is_refused_on_a_project_with_no_published_counterpart() {
        // The surface never offers it, so one arriving came from a hand-built
        // body. Stored, it renders "Reverted — keeps published" with no
        // published column beside it, in a radio group with no matching option —
        // so it shows as undecided and cannot be cleared.
        let (state, _) = test_state("review-revert-unpublished").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "9999", None, json!({ "name": "A brand new project" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/9999", "intent=save&decision.name=revert"),
            &session,
        )
        .await;

        assert_eq!(stored_review_state(&state, "9999").await.decision("name"), None);
    }

    #[tokio::test]
    async fn taking_a_review_over_keeps_the_reviewers_filter() {
        // The same rule as a save: a take-over that dropped the filter would
        // return a reviewer from "every field" to changed-only, as if rows had
        // disappeared.
        let (state, _) = test_state("review-takeover-filter").await;
        let (_, first) = a_reviewer(&state, "one@dasch.swiss", "First Reviewer").await;
        let (_, second) = a_reviewer(&state, "two@dasch.swiss", "Second Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        as_session(&app, enhanced("/editor/review/0801d", "intent=claim"), &first).await;
        let body = body_string(as_session(&app, get("/editor/review/0801d?show=all"), &second).await).await;
        // Two hidden filter inputs: the diff form's and the take-over form's.
        assert_eq!(body.matches(r#"name="show" value="all""#).count(), 2, "{body}");

        let region =
            body_string(as_session(&app, enhanced("/editor/review/0801d", "intent=claim&show=all"), &second).await)
                .await;
        assert!(region.contains("Show only changed fields"), "still on every field: {region}");
    }

    #[tokio::test]
    async fn the_in_place_editor_is_the_control_the_depositor_form_renders() {
        // Not a second dispatch. Keying off whether the value happens to hold a
        // newline would render `startDate` as free text where the form gives a
        // date picker, and lose `shortDescription` the form's live character counter.
        let (state, _) = test_state("review-controls").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "startDate": "2020-01-01", "shortDescription": "A new teaser." }),
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(body.contains(r#"id="startDate" name="startDate" type="date""#), "{body}");
        assert!(body.contains(r#"data-signals="{_count_shortDescription: "#), "{body}");
    }

    #[tokio::test]
    async fn the_in_place_editor_names_a_proposed_and_a_published_contributor() {
        let (state, _) = test_state("review-editor-contributors").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let proposed = a_person_proposal(&state, "0801d").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "attributions": [
                { "contributor": proposed.entity_id, "contributorType": ["Author"] },
                { "contributor": "person-001", "contributorType": ["Author"] },
            ] }),
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(body.contains(r#"<span class="font-semibold">Ada Lovelace</span>"#), "{body}");
        assert!(
            body.contains(r#"<span class="font-semibold">Philippe Gonzalez</span>"#),
            "{body}"
        );
        assert!(!body.contains("No person or organisation with this id"), "{body}");
    }

    #[tokio::test]
    async fn the_in_place_editor_names_a_published_funder() {
        let (state, _) = test_state("review-editor-funder").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "funding": [{ "funders": ["organization-002"], "number": "1" }] }),
        )
        .await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(
            body.contains(r#"<span class="font-semibold">Swiss National Science Foundation (SNSF)</span>"#),
            "{body}"
        );
        assert!(!body.contains("No person or organisation with this id"), "{body}");
    }

    #[tokio::test]
    async fn a_decision_is_stored_and_comes_back_on_the_next_load() {
        let (state, _) = test_state("review-decide").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced("/editor/review/0801d", "intent=save&decision.name=accept&name=A%20new%20name"),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.decision("name"), Some(Decision::Accept));
        assert_eq!(stored.substitute("name"), None, "nothing was edited");

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(body.contains("1 accepted"), "{body}");
    }

    #[tokio::test]
    async fn accept_all_decides_the_rows_nobody_has_looked_at() {
        // The batched select-all: one request over the whole selection, so a
        // partial failure is one server-side transaction rather than N.
        let (state, _) = test_state("review-accept-all").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "name": "A new name", "provenance": "New provenance" }),
        )
        .await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/0801d", "intent=accept-all&decision.name=revert"),
            &session,
        )
        .await;

        let stored = stored_review_state(&state, "0801d").await;
        // An explicit decision is not overwritten: "accept all remaining" means
        // the rows nobody has decided, not every row.
        assert_eq!(stored.decision("name"), Some(Decision::Revert));
        assert_eq!(stored.decision("provenance"), Some(Decision::Accept));
    }

    #[tokio::test]
    async fn editing_a_field_in_place_stores_a_substitute_and_keeps_what_was_submitted() {
        // Edit-in-place. A depositor's submission needs no second approver, so
        // their own value has to survive beside the substitution or nobody ever
        // sees what changed.
        let (state, _) = test_state("review-edit").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let submission = a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(
                "/editor/review/0801d",
                "intent=save&decision.name=accept&name=A%20reviewer%27s%20wording",
            ),
            &session,
        )
        .await;

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.substitute("name"), Some(&json!("A reviewer's wording")));

        let after = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.payload, submission.payload, "the submitted payload is never rewritten");
    }

    #[tokio::test]
    async fn an_in_place_edit_over_the_cap_re_renders_with_the_error_at_the_control() {
        let (state, _) = test_state("review-edit-too-long").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "shortDescription": "A short teaser" })).await;
        let app = test_app(&state);

        let save = format!(
            "intent=save&decision.shortDescription=accept&shortDescription={}",
            "x".repeat(SHORT_DESCRIPTION_MAX + 50)
        );
        let saved = as_session(&app, enhanced("/editor/review/0801d", &save), &session).await;
        let body = body_string(saved).await;

        let textarea = body
            .split("<textarea")
            .find(|textarea| textarea.contains(r#"name="shortDescription""#))
            .expect("the in-place control");
        assert!(textarea.contains(r#"aria-invalid="true""#), "{body}");
        assert!(
            body.contains(&format!(
                "Short description must be {SHORT_DESCRIPTION_MAX} characters or fewer."
            )),
            "{body}"
        );
    }

    #[tokio::test]
    async fn a_value_differing_only_in_whitespace_is_not_a_substitution() {
        // The reviewer's edit goes through the form's own applier, so it obeys
        // the rules that make an untouched value write no bytes. A second
        // comparison here would agree with them only by inspection.
        let (state, _) = test_state("review-untouched").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(
                "/editor/review/0801d",
                "intent=save&decision.name=accept&name=%20A%20new%20name%20",
            ),
            &session,
        )
        .await;

        assert_eq!(stored_review_state(&state, "0801d").await.substitute("name"), None);
    }

    #[tokio::test]
    async fn a_reverted_row_stores_no_substitute_even_if_a_value_is_posted() {
        // A reverted row renders read-only and posts no value control, so a
        // value arriving with one came from a hand-built body — and attaching
        // it to a decision that discards it would show a substitution the
        // surface never offered.
        let (state, _) = test_state("review-revert").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/0801d", "intent=save&decision.name=revert&name=Something%20else"),
            &session,
        )
        .await;

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.decision("name"), Some(Decision::Revert));
        assert_eq!(stored.substitute("name"), None);
    }

    #[tokio::test]
    async fn a_decision_on_a_field_the_submission_does_not_change_is_ignored() {
        // An unchanged field renders no decision control, so one naming it came
        // from a hand-built body. Honouring it would store a decision the
        // surface can never show, and therefore never undo.
        let (state, _) = test_state("review-unchanged").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(
                "/editor/review/0801d",
                "intent=save&decision.name=accept&decision.shortDescription=revert",
            ),
            &session,
        )
        .await;

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.decision("shortDescription"), None);
    }

    #[tokio::test]
    async fn an_unknown_decision_leaves_the_field_undecided() {
        // Silently reading one as `Accept` would approve a change on the
        // strength of a value this build does not understand.
        let (state, _) = test_state("review-unknown-decision").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced("/editor/review/0801d", "intent=save&decision.name=approve"),
            &session,
        )
        .await;

        assert_eq!(stored_review_state(&state, "0801d").await.decision("name"), None);
    }

    #[tokio::test]
    async fn a_save_comes_back_showing_what_the_reviewer_was_looking_at() {
        // The form carries its own filter. Without it a reviewer on "every
        // field" is silently returned to the changed-only view by their own
        // save, without even a navigation to explain it.
        let (state, _) = test_state("review-filter").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let all = body_string(as_session(&app, get("/editor/review/0801d?show=all"), &session).await).await;
        assert!(all.contains(r#"name="show" value="all""#), "{all}");

        let region = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d", "intent=save&show=all&decision.name=accept"),
                &session,
            )
            .await,
        )
        .await;
        assert!(region.contains("Show only changed fields"), "still on every field: {region}");
    }

    #[tokio::test]
    async fn a_save_answers_the_region_rather_than_a_document() {
        // A full document would hand Datastar an `<html>` to patch; the write never navigated,
        // so the region is the whole answer.
        let (state, _) = test_state("review-enhanced").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced("/editor/review/0801d", "intent=save&decision.name=accept"),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.starts_with(r#"<section id="review-surface""#), "{body}");
        assert!(!body.contains("<!DOCTYPE html>"), "{body}");
        assert!(body.contains("Saved at "), "{body}");
    }

    #[tokio::test]
    async fn no_get_on_this_surface_changes_anything_and_every_write_url_answers_get() {
        // A state-changing `GET` is the one thing the `Sec-Fetch-Site` control
        // cannot cover, because a navigation from anywhere is a `GET`. Opening
        // the diff is the tempting place to break that — claiming on open is
        // one line — and it would also make a shared link claim the submission
        // for whoever followed it.
        let (state, _) = test_state("review-method").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        // The write URL answers `GET`, so a refused write re-renders somewhere
        // a reader can stay rather than at a bare 405.
        let response = as_session(&app, get("/editor/review/0801d"), &session).await;
        assert_eq!(response.status(), StatusCode::OK);

        let after = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.state, SubmissionState::Submitted, "opening it must not claim it");
        assert_eq!(after.reviewed_by, None);
        assert_eq!(after.review_state, None);
    }

    #[tokio::test]
    async fn a_multilingual_field_is_edited_one_language_at_a_time() {
        // The insta snapshots cover the markup; this covers the round trip,
        // which is where a language map's names and its applier have to agree.
        let (state, _) = test_state("review-multilingual").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, json!({ "abstract": { "en": "A submitted abstract." } })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert!(body.contains(r#"name="abstract.en""#), "{body}");

        as_session(
            &app,
            enhanced(
                "/editor/review/0801d",
                "intent=save&decision.abstract=accept&abstract.en=A%20reviewed%20abstract.",
            ),
            &session,
        )
        .await;

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.substitute("abstract"), Some(&json!({ "en": "A reviewed abstract." })));
    }

    // --- Row actions in the in-place editor ------------------------------

    /// Two alternative names where 0801d publishes one, so the field is a changed row of the diff.
    fn two_alternative_names() -> Value {
        json!({ "alternativeNames": [{ "de": "BEBB" }, { "en": "Bernoulli-Euler letters" }] })
    }

    /// Both submitted alternative names, as the in-place editor posts them.
    const ALTERNATIVE_NAMES: &str = "alternativeNames.row=r0&alternativeNames.r0.lang=de\
                                     &alternativeNames.r0.text=BEBB&alternativeNames.row=r1\
                                     &alternativeNames.r1.lang=en&alternativeNames.r1.text=Bernoulli-Euler+letters";

    /// How many rows the in-place editor renders for `field`: one hidden `{field}.row` each.
    fn rows_of(body: &str, field: &str) -> usize {
        body.matches(&format!(r#"name="{field}.row""#)).count()
    }

    #[tokio::test]
    async fn removing_a_row_stores_the_substitute_without_it_and_keeps_the_decision() {
        let (state, _) = test_state("review-row-remove").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, two_alternative_names()).await;
        let app = test_app(&state);

        let before = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;
        assert_eq!(rows_of(&before, "alternativeNames"), 2, "{before}");

        let response = as_session(
            &app,
            enhanced(
                "/editor/review/0801d/fields/alternativeNames/r0/remove",
                &format!("{ALTERNATIVE_NAMES}&decision.alternativeNames=accept"),
            ),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert_eq!(rows_of(&body, "alternativeNames"), 1, "{body}");

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(
            stored.substitute("alternativeNames"),
            Some(&json!([{ "en": "Bernoulli-Euler letters" }]))
        );
        assert_eq!(stored.decision("alternativeNames"), Some(Decision::Accept));
    }

    #[tokio::test]
    async fn a_row_action_while_a_prompt_is_open_re_renders_it() {
        let (state, _) = test_state("review-row-keeps-prompt").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, two_alternative_names()).await;
        let app = test_app(&state);

        let body = format!("{}={}&{ALTERNATIVE_NAMES}", page::PROMPT, page::REJECT);
        let region = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d/fields/alternativeNames/add", &body),
                &session,
            )
            .await,
        )
        .await;
        assert!(region.contains("Yes, reject"), "{region}");
        assert_eq!(rows_of(&region, "alternativeNames"), 3, "{region}");
    }

    #[tokio::test]
    async fn adding_a_row_renders_one_more_and_stores_nothing_for_it() {
        let (state, _) = test_state("review-row-add").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, two_alternative_names()).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced("/editor/review/0801d/fields/alternativeNames/add", ALTERNATIVE_NAMES),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert_eq!(rows_of(&body, "alternativeNames"), 3, "{body}");

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.substitute("alternativeNames"), None);
    }

    #[tokio::test]
    async fn a_row_action_on_a_field_without_a_row_control_is_a_404_and_stores_nothing() {
        let (state, _) = test_state("review-row-unknown").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        let mut changes = two_alternative_names();
        changes["name"] = json!("A new name");
        a_submission(&state, "0801d", None, changes).await;
        let app = test_app(&state);

        // `keywords` has rows but is unchanged; `name` is changed but has no rows.
        for uri in [
            "/editor/review/0801d/fields/keywords/add",
            "/editor/review/0801d/fields/keywords/r0/remove",
            "/editor/review/0801d/fields/name/add",
        ] {
            let response = as_session(
                &app,
                enhanced(uri, &format!("{ALTERNATIVE_NAMES}&decision.alternativeNames=accept")),
                &session,
            )
            .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }

        let after = SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.review_state, None, "no decision was stored");
        assert_eq!(after.state, SubmissionState::Submitted, "nobody claimed it");
    }

    #[tokio::test]
    async fn removing_a_row_of_a_reverted_field_stores_the_revert_with_no_substitute() {
        let (state, _) = test_state("review-row-revert").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, two_alternative_names()).await;
        let app = test_app(&state);

        as_session(
            &app,
            enhanced(
                "/editor/review/0801d/fields/alternativeNames/r0/remove",
                &format!("{ALTERNATIVE_NAMES}&decision.alternativeNames=revert"),
            ),
            &session,
        )
        .await;

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(stored.decision("alternativeNames"), Some(Decision::Revert));
        assert_eq!(stored.substitute("alternativeNames"), None);
    }

    #[tokio::test]
    async fn a_row_action_keeps_the_reviewers_filter() {
        let (state, _) = test_state("review-row-filter").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, two_alternative_names()).await;
        let app = test_app(&state);

        let changed_only = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d/fields/alternativeNames/add", ALTERNATIVE_NAMES),
                &session,
            )
            .await,
        )
        .await;
        assert!(!changed_only.contains("Shortcode"), "{changed_only}");

        let every_field = body_string(
            as_session(
                &app,
                enhanced(
                    "/editor/review/0801d/fields/alternativeNames/add",
                    &format!("{ALTERNATIVE_NAMES}&show=all"),
                ),
                &session,
            )
            .await,
        )
        .await;
        assert!(every_field.contains("Shortcode"), "{every_field}");
    }

    #[tokio::test]
    async fn a_save_after_an_add_renders_without_the_blank_row() {
        let (state, _) = test_state("review-row-add-then-save").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(&state, "0801d", None, two_alternative_names()).await;
        let app = test_app(&state);

        let added = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d/fields/alternativeNames/add", ALTERNATIVE_NAMES),
                &session,
            )
            .await,
        )
        .await;
        assert_eq!(rows_of(&added, "alternativeNames"), 3, "{added}");

        let saved = body_string(
            as_session(
                &app,
                enhanced(
                    "/editor/review/0801d",
                    "intent=save&decision.alternativeNames=accept\
                     &alternativeNames.row=r0&alternativeNames.r0.lang=de&alternativeNames.r0.text=BEBB\
                     &alternativeNames.row=r1&alternativeNames.r1.lang=en&alternativeNames.r1.text=Edited\
                     &alternativeNames.row=r2&alternativeNames.r2.lang=&alternativeNames.r2.text=",
                ),
                &session,
            )
            .await,
        )
        .await;
        assert_eq!(rows_of(&saved, "alternativeNames"), 2, "{saved}");

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(
            stored.substitute("alternativeNames"),
            Some(&json!([{ "de": "BEBB" }, { "en": "Edited" }]))
        );
        assert_eq!(stored.decision("alternativeNames"), Some(Decision::Accept));
    }

    #[tokio::test]
    async fn removing_a_contributor_row_stores_the_substitute_without_it() {
        let (state, _) = test_state("review-row-remove-contributor").await;
        let (_, session) = a_reviewer(&state, "rdu@dasch.swiss", "A Reviewer").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "attributions": [
                { "contributor": "person-001", "contributorType": ["Author"] },
                { "contributor": "person-002", "contributorType": ["Author"] },
            ] }),
        )
        .await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced(
                "/editor/review/0801d/fields/attributions/r1/remove",
                "decision.attributions=&attributions.row=r0&attributions.r0.contributor=person-001\
                 &attributions.r0.role=Author&attributions.row=r1&attributions.r1.contributor=person-002\
                 &attributions.r1.role=Author",
            ),
            &session,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);

        let stored = stored_review_state(&state, "0801d").await;
        assert_eq!(
            stored.substitute("attributions"),
            Some(&json!([{ "contributor": "person-001", "contributorType": ["Author"] }]))
        );
    }

    // --- Entity proposals -----------------------------------------------

    #[tokio::test]
    async fn a_posted_entity_decision_is_stored_on_the_right_proposal() {
        let (state, _) = test_state("review-entity-decision").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let proposal = a_person_proposal(&state, "0801d").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let body = format!("intent=save&{}.{}=accept", page::ENTITY_DECISION_PREFIX, proposal.entity_id);
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let stored = EntityProposalRepository::find(&*state.editor, proposal.id)
            .await
            .unwrap()
            .expect("the proposal survives");
        assert_eq!(stored.decision, Some(ProposalDecision::Accept));
    }

    #[tokio::test]
    async fn two_same_named_proposals_get_distinct_row_labels_and_decision_legends() {
        let (state, _) = test_state("review-entity-same-name").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let first = a_person_proposal(&state, "0801d").await;
        let second = a_person_proposal(&state, "0801d").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let body = body_string(as_session(&app, get("/editor/review/0801d"), &session).await).await;

        for proposal in [&first, &second] {
            let label = format!("Ada Lovelace (person, {})", proposal.entity_id);
            assert!(body.contains(&format!("<strong>{label}</strong>")), "{label} missing: {body}");
            assert!(body.contains(&format!("{label} — decision")), "{label} legend missing: {body}");
        }
        assert!(!body.contains("<strong>Ada Lovelace (person)</strong>"), "{body}");
    }

    #[tokio::test]
    async fn an_unknown_posted_entity_decision_leaves_the_proposal_undecided() {
        // Silently reading one as `Accept` would approve an entity on the strength of a value this
        // build does not understand — the same argument `ProposalDecision`'s own `FromStr` makes.
        let (state, _) = test_state("review-entity-decision-unknown").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let proposal = a_person_proposal(&state, "0801d").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let body = format!("intent=save&{}.{}=maybe", page::ENTITY_DECISION_PREFIX, proposal.entity_id);
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let stored = EntityProposalRepository::find(&*state.editor, proposal.id)
            .await
            .unwrap()
            .expect("the proposal survives");
        assert_eq!(stored.decision, None);
    }

    #[tokio::test]
    async fn a_decision_for_a_proposal_not_on_this_submission_is_ignored() {
        // The same reason `decisions` ignores a decision naming an unchanged field: it came
        // from a hand-built body, and storing it would record something the surface can never show.
        let (state, _) = test_state("review-entity-decision-foreign").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let elsewhere = a_person_proposal(&state, "080C").await;
        a_submission(&state, "0801d", None, json!({ "name": "A new name" })).await;
        let app = test_app(&state);

        let body = format!("intent=save&{}.{}=accept", page::ENTITY_DECISION_PREFIX, elsewhere.entity_id);
        as_session(&app, enhanced("/editor/review/0801d", &body), &session).await;

        let stored = EntityProposalRepository::find(&*state.editor, elsewhere.id)
            .await
            .unwrap()
            .expect("the proposal survives");
        assert_eq!(
            stored.decision, None,
            "a decision naming another project's proposal must not be stored"
        );
    }

    #[tokio::test]
    async fn approve_is_refused_while_an_entity_proposal_is_undecided() {
        let (state, _) = test_state("review-approve-entity-undecided").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_person_proposal(&state, "0801d").await;
        a_submission(&state, "0801d", None, json!({ "name": "A New Title" })).await;
        let app = test_app(&state);

        let response = as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;

        let body = body_string(response).await;
        assert!(body.contains("proposed person or organisation"), "{body}");
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn request_changes_and_reject_are_not_gated_by_an_entity_proposal() {
        // Neither commits anything, and an undecided or rejected proposal is an ordinary state to
        // return or discard a submission in — the same argument the field gate already makes.
        for (intent, shortcode) in [(page::REQUEST_CHANGES, "0801d"), (page::REJECT, "080C")] {
            let (state, _) = test_state(&format!("review-entity-not-gated-{intent}")).await;
            let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
            let proposal = a_person_proposal(&state, shortcode).await;
            a_submission(
                &state,
                shortcode,
                None,
                json!({ "attributions": [{ "contributor": proposal.entity_id, "contributorType": ["Author"] }] }),
            )
            .await;
            let app = test_app(&state);

            let response = as_session(
                &app,
                enhanced(
                    &format!("/editor/review/{shortcode}"),
                    &finishing(intent, &[("attributions", "accept")], "A reason"),
                ),
                &session,
            )
            .await;

            let body = body_string(response).await;
            assert!(
                !body.contains("has to be decided") && !body.contains("still refers to a proposed"),
                "{intent}: {body}"
            );
        }
    }

    #[tokio::test]
    async fn approve_is_refused_when_the_payload_still_references_a_rejected_proposal() {
        // The point of the chunk: an approval must not ship a reference to an entity that is about
        // to be rejected.
        let (state, _) = test_state("review-approve-dangling-entity").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let proposal = a_person_proposal(&state, "0801d").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "attributions": [{ "contributor": proposal.entity_id, "contributorType": ["Author"] }] }),
        )
        .await;
        let app = test_app(&state);

        let reject_body = format!(
            "{}&{}.{}=reject",
            finishing(page::APPROVE, &[("attributions", "accept")], ""),
            page::ENTITY_DECISION_PREFIX,
            proposal.entity_id
        );
        let response = as_session(&app, enhanced("/editor/review/0801d", &reject_body), &session).await;

        // The regression test for the trap: the rejection lands as a `decision`, but the proposal's
        // own `status` never moves off `Submitted` outside `ReviewRoundRepository::approve`'s own
        // transaction, which never runs because the gate refuses first. A scope built from every
        // `Submitted` proposal regardless of `decision` would resolve this reference anyway
        // (`EntityProposal::is_referenceable` is status-based) and this gate would never fire.
        let stored = EntityProposalRepository::find(&*state.editor, proposal.id)
            .await
            .unwrap()
            .expect("the proposal survives");
        assert_eq!(stored.status, ProposalStatus::Submitted, "the trap: still Submitted");
        assert_eq!(stored.decision, Some(ProposalDecision::Reject));

        let body = body_string(response).await;
        assert!(body.contains("Contributors"), "the referencing field is named: {body}");
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_empty()
        );

        // The positive control: the same submission with the proposal accepted approves fine, and
        // maps its status the way `ReviewRoundRepository::approve`'s own tests already pin.
        let accept_body = format!(
            "{}&{}.{}=accept",
            finishing(page::APPROVE, &[("attributions", "accept")], ""),
            page::ENTITY_DECISION_PREFIX,
            proposal.entity_id
        );
        as_session(&app, enhanced("/editor/review/0801d", &accept_body), &session).await;

        assert_eq!(the_round(&state, "0801d").await.outcome, ReviewOutcome::Approved);
        let accepted = EntityProposalRepository::find(&*state.editor, proposal.id)
            .await
            .unwrap()
            .expect("the proposal survives");
        assert_eq!(accepted.status, ProposalStatus::Accepted);
    }

    #[tokio::test]
    async fn approving_a_project_again_supersedes_the_earlier_record() {
        // A record is whole-project, so a newer approval fully contains an older one — the
        // earlier row must be gone, not sitting beside it on its way to a second, conflicting
        // pull request.
        let (state, _) = test_state("review-approve-supersede").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let app = test_app(&state);

        a_submission(&state, "0801d", None, json!({ "name": "First approval" })).await;
        as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;
        let first = the_record(&state, "0801d").await;

        a_submission(&state, "0801d", None, json!({ "name": "Second approval" })).await;
        as_session(
            &app,
            enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
            &session,
        )
        .await;
        let second = the_record(&state, "0801d").await;

        assert_ne!(first.id, second.id, "the newer record replaced the older one");
        assert!(second.payload.contains("Second approval"), "{}", second.payload);
    }

    #[tokio::test]
    async fn approve_is_refused_when_a_kept_proposal_was_edited_to_a_script_link_after_submit() {
        // A submitted proposal stays editable, so a value the submit gate never saw reaches
        // approval; accepted, it renders as an `href` on the public page.
        let (state, _) = test_state("review-approve-proposal-link").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        let proposal = a_person_proposal(&state, "0801d").await;
        a_submission(
            &state,
            "0801d",
            None,
            json!({ "attributions": [{ "contributor": proposal.entity_id, "contributorType": ["Author"] }] }),
        )
        .await;
        let edited = json!({
            "givenNames": ["Ada"],
            "familyNames": ["Lovelace"],
            "jobTitles": [],
            "sameAs": [{ "type": "URL", "url": "javascript:alert(1)" }],
        });
        EntityProposalRepository::update_payload(&*state.editor, proposal.id, &edited.to_string(), Utc::now())
            .await
            .unwrap();
        let app = test_app(&state);

        let approve = format!(
            "{}&{}.{}=accept",
            finishing(page::APPROVE, &[("attributions", "accept")], ""),
            page::ENTITY_DECISION_PREFIX,
            proposal.entity_id
        );
        let body = body_string(as_session(&app, enhanced("/editor/review/0801d", &approve), &session).await).await;

        assert!(body.contains(APPROVE_REFUSED_PROPOSAL), "{body}");
        assert!(body.contains("Ada Lovelace"), "the proposal is named: {body}");
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_empty(),
            "no approved record was created"
        );
    }

    #[tokio::test]
    async fn approve_is_refused_while_a_value_lacks_its_format_in_an_rdu_only_field() {
        let (state, _) = test_state("review-approve-format").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "documentationMaterial": ["www.dasch.swiss"] })).await;
        let app = test_app(&state);

        let body = body_string(
            as_session(
                &app,
                enhanced(
                    "/editor/review/0801d",
                    &finishing(page::APPROVE, &[("documentationMaterial", "accept")], ""),
                ),
                &session,
            )
            .await,
        )
        .await;

        assert!(body.contains(APPROVE_REFUSED_FORMAT), "{body}");
        assert!(body.contains("Documentation material."), "the field is named: {body}");
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_empty(),
            "no approved record was created"
        );
    }

    #[tokio::test]
    async fn approve_is_refused_when_the_decided_draft_cannot_become_a_project_file() {
        // A draft may omit a required field; only `to_raw` catches it. Checked here so
        // a permissive draft is refused before an approved record exists, not later when
        // something tries to serve it.
        let (state, _) = test_state("review-approve-unpublishable").await;
        let (_, session) = a_reviewer(&state, "rdu@x.test", "An RDU Member").await;
        a_submission(&state, "0801d", None, json!({ "name": null })).await;
        let app = test_app(&state);

        let body = body_string(
            as_session(
                &app,
                enhanced("/editor/review/0801d", &finishing(page::APPROVE, &[("name", "accept")], "")),
                &session,
            )
            .await,
        )
        .await;

        assert!(body.contains(APPROVE_REFUSED_UNPUBLISHABLE), "{body}");
        assert!(
            editor_core::repository::ApprovedRecordRepository::find_by_shortcode(&*state.editor, "0801d")
                .await
                .unwrap()
                .is_empty(),
            "no approved record was created"
        );
        assert!(ReviewRoundRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .unwrap()
            .is_empty());
    }
}
