//! The review queue and the field-by-field diff surface.
//!
//! [`queue`] is `GET /editor/review`; [`page`] is `GET /editor/review/{shortcode}` and
//! [`region`] is the part a decision save replaces, the same split as
//! [`section`](super::section).
//!
//! The diff is one form, not one request per field: every decision and every
//! substituted value arrives in one body and is written in one transaction, so
//! a dropped connection cannot leave a submission half-decided. It posts with
//! the same `@post(..., {contentType: 'form'})` the section form uses, on every
//! change, with no intent, which is a save. The submit button's name reaches the
//! server (Datastar's form mode appends `SubmitEvent.submitter`), which is what
//! lets "Accept all remaining" and the finishing actions be buttons on one form.
//!
//! A decision posts under `decision.{field}`; a substituted value posts under
//! the field's own name, exactly what the section form posts, so a reviewer's
//! edit goes through the same appliers as a depositor's. No registry id begins
//! with `decision.`, so the two cannot collide.
//!
//! A project with no published counterpart gets no revert: reverting means
//! keeping the published value, and there is none, so the choice would silently
//! unset a field the contract requires. Accept and edit-in-place still apply.

use deposit_shell::apps::{editor_path, EDITOR};
use editor_core::agents::AgentScope;
use editor_core::draft::ProjectDraft;
use editor_core::form::obligation::has_value;
use editor_core::form::registry::Field;
use editor_core::form::{format, FormBody, Shape};
use editor_core::proposals::{EntityProposal, ProposalDecision, ProposalKind, ProposalOperation};
use editor_core::records::SubmissionState;
use editor_core::review::{Decision, DECISION_PREFIX, FIELD_NOTE_PREFIX};
use maud::{html, Markup};
use mosaic_tiles::alert::{alert, AlertVariant};
use mosaic_tiles::badge::{badge, BadgeSize, BadgeVariant};
use mosaic_tiles::button::{button, ButtonSize, ButtonType, ButtonVariant};
use mosaic_tiles::link::link;
use mosaic_tiles::radio_group::radio_group;
use mosaic_tiles::table::{table, table_cell, table_head_cell};
use mosaic_tiles::textarea::textarea;
use mosaic_tiles::ComponentBuilder;
use serde_json::Value;
use shared_datastar as datastar;

use super::{AUTOSAVE_NOT_COMBOBOX, LIST_TABLE};
use crate::entity;
use crate::entity::Precedence;
use crate::form::read::{member_field, member_label, read_only_value, Reading};
use crate::form::widgets::{control, is_emptied, tier_pill, Rows};
use crate::form::INTENT;

/// The id a write's patch targets, and the anchor a save returns to.
pub const REGION_ID: &str = "review-surface";

/// The name a proposed entity's decision control posts under, before its
/// `entity_id`: [`DECISION_PREFIX`]'s counterpart for a proposal. A separate
/// prefix because the vocabularies differ (accept/reject here, accept/revert
/// there). No registry field id begins with `entity`, pinned by
/// `tests::no_registry_field_id_begins_with_the_entity_decision_prefix`.
pub const ENTITY_DECISION_PREFIX: &str = "entity";

/// Store the decisions and substitutions the body carries.
pub const SAVE: &str = "save";

/// Store them, and accept every row nobody has decided yet.
pub const ACCEPT_ALL: &str = "accept-all";

/// Take the submission over, without deciding anything.
pub const CLAIM: &str = "claim";

/// Claim the submission from the queue: the same write as [`CLAIM`], answered by
/// navigating to the review, because the queue holds none of the regions a claim
/// re-renders.
pub const OPEN: &str = "open";

/// Accept the submission: it becomes an approved record on its way to a pull
/// request.
pub const APPROVE: &str = "approve";

/// Return the submission to the depositor as a draft, with the note.
pub const REQUEST_CHANGES: &str = "request-changes";

/// Discard the submission, leaving published metadata unchanged.
pub const REJECT: &str = "reject";

/// The name the reviewer's note posts under.
pub const NOTE: &str = "note";

/// The name the open confirmation prompt's intent posts under, so a save made while it is open
/// renders it again rather than closing it under the reviewer.
pub const PROMPT: &str = "prompt";

/// Close the open confirmation prompt: a save whose answer renders no prompt.
pub const NOT_NOW: &str = "not-now";

/// The name the rendered submission's id posts under. A page left open across a request for changes
/// and a resubmission posts the earlier submission's id, and the write is refused: the shortcode in
/// the URL names the new one.
pub const SUBMISSION: &str = "submission";

/// The pair a confirmation's own submit adds, telling the second post of a
/// terminating action from the first. A hidden input rather than a different
/// intent value, so the two-step shape does not double the verb list; a body
/// naming an intent without this gets the prompt, never the write.
pub const CONFIRMED: &str = "confirmed";

// --- The queue ------------------------------------------------------------

/// One pending submission, as the queue renders it.
pub struct QueueRow<'a> {
    /// The published project's shortcode as written in its file, or the stored
    /// (folded) key for a project the published set does not hold.
    pub shortcode: &'a str,
    /// `None` for a project that exists only locally.
    pub project_name: Option<&'a str>,
    /// The submitter's name, `None` once that account is removed — the row
    /// survives, so this reads as unknown rather than dangling.
    pub last_editor: Option<&'a str>,
    /// Already formatted; the server owns the format.
    pub submitted_at: &'a str,
    /// Who has the submission open, and `None` while nobody has picked it up.
    pub reviewer: Option<&'a str>,
    pub state: SubmissionState,
}

/// One draft, as the queue renders it.
pub struct DraftRow<'a> {
    pub shortcode: &'a str,
    pub project_name: Option<&'a str>,
    pub last_editor: Option<&'a str>,
    /// Already formatted.
    pub updated_at: &'a str,
}

/// `GET /editor/review`: every pending submission, then the drafts in progress. A draft is
/// not reviewable, so it is a separate table rather than a row with no controls.
pub fn queue(pending: &[QueueRow<'_>], drafts: &[DraftRow<'_>]) -> Markup {
    html! {
        div class="py-8" {
            h1 class="font-display font-semibold text-2xl text-neutral-900 mb-2" { "Review queue" }
            p class="text-neutral-600 mb-6" {
                "Oldest first. Every RDU member sees every pending submission and every draft in progress — access here is \
                 role-based, not per project."
            }
            @if pending.is_empty() {
                p class="text-neutral-600 mb-8" { "No submissions are waiting for review." }
            } @else { (pending_table(pending)) }
            h2 class="font-display font-semibold text-xl text-neutral-900 mt-10 mb-2" {
                "Drafts in progress"
            }
            p class="text-neutral-600 mb-4" {
                "Work a depositor has saved but not submitted. Nothing here is waiting on you; open one to help \
                 somebody who is stuck."
            }
            @if drafts.is_empty() {
                p class="text-neutral-600" { "No drafts are in progress." }
            } @else { (drafts_table(drafts)) }
        }
    }
}

fn pending_table(rows: &[QueueRow<'_>]) -> Markup {
    let actions = html! {
        span class="sr-only" { "Actions" }
    };
    let head = html! {
        tr {
            (table_head_cell("Shortcode"))
            (table_head_cell("Project"))
            (table_head_cell("Last editor"))
            (table_head_cell("Submitted"))
            (table_head_cell("Status"))
            (table_head_cell(actions))
        }
    };
    let body = html! {
        @for row in rows { (pending_row(row)) }
    };
    html! {
        ({
            table("Pending submissions")
                .align_middle()
                .head(head)
                .body(body)
                .class(LIST_TABLE)
        })
    }
}

fn pending_row(row: &QueueRow<'_>) -> Markup {
    let name = project_cell(row.shortcode, row.project_name);
    html! {
        tr {
            ({
                table_cell(
                    html! {
                        span class = "font-mono text-sm" { (row.shortcode) }
                    },
                )
            })
            (table_cell(name))
            (table_cell(editor_name(row.last_editor)))
            ({
                table_cell(
                    html! {
                        span class = "text-sm" { (row.submitted_at) }
                    },
                )
            })
            (table_cell(queue_status(row)))
            (table_cell(review_control(row)))
        }
    }
}

/// What the queue says about who holds a submission, coloured as [`crate::state_badge`] colours
/// Submitted and In review.
fn queue_status(row: &QueueRow<'_>) -> Markup {
    let (label, variant) = match (row.state, row.reviewer) {
        (SubmissionState::InReview, Some(reviewer)) => (format!("With {reviewer}"), BadgeVariant::Primary),
        (SubmissionState::InReview, None) => ("In review".to_string(), BadgeVariant::Primary),
        _ => ("Waiting".to_string(), BadgeVariant::Info),
    };
    html! {
        (badge(label).variant(variant).size(BadgeSize::Small).status())
    }
}

/// The control that opens a submission. A `POST`, not a link: opening claims
/// it, and a state-changing `GET` is one the `Sec-Fetch-Site` control cannot
/// cover. A Datastar post to the review URL; the answer navigates there.
fn review_control(row: &QueueRow<'_>) -> Markup {
    let action = format!("{EDITOR}/review/{}", row.shortcode);
    let label = if row.state == SubmissionState::InReview {
        "Open"
    } else {
        "Start review"
    };
    html! {
        form method="post" action=(action) data-on:submit=(datastar::post(&action).form()) {
            input type="hidden" name=(INTENT) value=(OPEN);
            ({
                button(label)
                    .button_type(ButtonType::Submit)
                    .variant(ButtonVariant::Primary)
                    .size(ButtonSize::Compact)
                    .aria_label(format!("{label} {}", row.shortcode))
            })
        }
    }
}

fn drafts_table(rows: &[DraftRow<'_>]) -> Markup {
    let head = html! {
        tr {
            (table_head_cell("Shortcode"))
            (table_head_cell("Project"))
            (table_head_cell("Last editor"))
            (table_head_cell("Last saved"))
        }
    };
    let body = html! {
        @for row in rows { (draft_row(row)) }
    };
    html! {
        (table("Drafts in progress").head(head).body(body).class(LIST_TABLE))
    }
}

fn draft_row(row: &DraftRow<'_>) -> Markup {
    let name = project_cell(row.shortcode, row.project_name);
    html! {
        tr {
            ({
                table_cell(
                    html! {
                        span class = "font-mono text-sm" { (row.shortcode) }
                    },
                )
            })
            (table_cell(name))
            (table_cell(editor_name(row.last_editor)))
            ({
                table_cell(
                    html! {
                        span class = "text-sm" { (row.updated_at) }
                    },
                )
            })
        }
    }
}

/// The Project cell of both queue tables, so a name renders identically in either.
fn project_cell(shortcode: &str, name: Option<&str>) -> Markup {
    let label = html! {
        @match name {
            Some(name) => (name)
            None => span class="italic" { "Not published yet (" (shortcode) ")" }
        }
    };
    html! {
        (link(label, format!("{EDITOR}/projects/{shortcode}")))
    }
}

/// An account name, or what is shown once the account is gone: the row outlives
/// its author by design, so the absence is stated rather than left as an empty
/// cell that reads as a bug.
fn editor_name(name: Option<&str>) -> Markup {
    html! {
        @match name {
            Some(name) => (name)
            None => span class="italic text-neutral-600" { "Account removed" }
        }
    }
}

// --- The diff surface -----------------------------------------------------

const HEADING: &str = "font-display font-semibold text-2xl text-neutral-900";

const TEXT_LINK: &str = "text-primary-600 underline underline-offset-2";

/// A diff row's frame and header, by where the row stands: blue to review, green accepted, amber
/// sent back to the depositor, neutral otherwise. Amber only there: it is kept for what somebody
/// must act on (DEV-7692), and a field marked Needs change is what the depositor must fix.
#[derive(Clone, Copy)]
enum RowTone {
    ToReview,
    Accepted,
    NeedsChange,
    Neutral,
}

impl RowTone {
    fn frame(self) -> &'static str {
        match self {
            Self::ToReview => "rounded border border-primary-200 bg-white",
            Self::Accepted => "rounded border border-success-200 bg-white",
            Self::NeedsChange => "rounded border border-warning-200 bg-white",
            Self::Neutral => "rounded border border-neutral-200 bg-white",
        }
    }

    fn header(self) -> &'static str {
        match self {
            Self::ToReview => {
                "flex flex-wrap items-center gap-3 rounded-t border-b border-primary-200 bg-primary-50 px-4 py-2 \
                 text-primary-700"
            }
            Self::Accepted => {
                "flex flex-wrap items-center gap-3 rounded-t border-b border-success-200 bg-success-50 px-4 py-2 \
                 text-success-700"
            }
            Self::NeedsChange => {
                "flex flex-wrap items-center gap-3 rounded-t border-b border-warning-200 bg-warning-50 px-4 py-2 \
                 text-warning-700"
            }
            Self::Neutral => {
                "flex flex-wrap items-center gap-3 rounded-t border-b border-neutral-200 bg-neutral-50 px-4 py-2 \
                 text-neutral-900"
            }
        }
    }
}

const VALUE_COLUMNS: &str = "grid grid-cols-1 md:grid-cols-2";

const VALUE_COLUMN: &str = "px-4 py-3";

const SECOND_VALUE_COLUMN: &str = "px-4 py-3 border-t border-neutral-100 md:border-t-0 md:border-l";

const VALUE_CAPTION: &str = "mb-2 text-xs font-bold uppercase tracking-wide text-neutral-600";

/// The parts of a row a value is named by, each an id `{prefix}-{part}` under the row's prefix.
const LABEL: &str = "label";
const PUBLISHED: &str = "published";
const SUBMITTED: &str = "submitted";
const PROPOSED: &str = "proposed";
const ORIGINAL: &str = "original";
const EDIT: &str = "edit";
const FIELD_NOTE: &str = "field-note";

/// One value of a row, read for the reviewer and named by the row's label and the value's own
/// caption, so the values of one row are told apart.
fn read_value(
    shape: Option<Shape>,
    member: &str,
    value: Option<&Value>,
    agents: Option<&AgentScope<'_>>,
    prefix: &str,
    caption: &str,
) -> Markup {
    let names = format!("{prefix}-{LABEL} {prefix}-{caption}");
    let reading = Reading {
        agents,
        precedence: Precedence::Published,
        labelled_by: Some(&names),
    };
    read_only_value(shape, member, value, reading)
}

/// A link is exempt from the grey and struck itself: Mosaic's link is inline-flex, which the
/// wrapper's strike does not reach, and grey would leave it looking like plain text.
const OLD_VALUE: &str = "line-through decoration-danger-600 [&_*:not(a)]:text-neutral-600 [&_a]:line-through \
                         [&_a]:decoration-danger-600";

const NEW_VALUE: &str = "bg-success-50 pl-2 shadow-[inset_2px_0_0_var(--color-success-600)]";

/// The name the diff form posts its current filter under, so a save comes back
/// showing what the reviewer was looking at.
pub const SHOW: &str = "show";

/// The value [`Filter::All`] posts and reads.
pub const SHOW_ALL: &str = "all";

/// Which rows the surface is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Only the fields the submission changes, and the empty ones needed before publication. The
    /// default: a submission usually changes a few of some thirty members, and every row would
    /// bury them.
    Changed,
    /// Every field, changed or not, empty registry fields included.
    All,
}

impl Filter {
    /// The query string this filter is reached by, empty for the default.
    #[must_use]
    pub const fn query(self) -> &'static str {
        match self {
            Self::Changed => "",
            Self::All => "?show=all",
        }
    }
}

/// What the `POST` that led to this rendering did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice<'a> {
    /// The decisions were stored, at this time of day. Shown beside the tally, outside the live
    /// region: an autosave follows every change, and announcing each would speak on every arrow
    /// key.
    Saved(&'a str),
    /// The reviewer took the submission over from somebody else.
    Claimed,
    /// Nothing was stored, and why.
    Refused(&'a str),
}

/// A finished review round, as the surface confirms it. Its own type rather than
/// [`Notice`] variants because a finished round has no diff left to render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finished {
    /// An `approved_records` row now holds what was approved.
    Approved,
    /// The project is back with the depositor.
    ChangesRequested,
    /// Discarded, published metadata unchanged.
    Rejected,
}

/// One field, as the diff renders it.
pub struct ReviewRow<'a> {
    /// The project member name. The key for the decision control, the
    /// substituted value's control, and the stored decision.
    pub field: &'a str,
    /// The registry entry, or `None` for a member the form does not know, which is
    /// what a field added to the contract without an editor change looks like. It
    /// decides both wording and control, so review and form cannot differ.
    pub registry: Option<&'static Field>,
    pub published: Option<&'a Value>,
    /// The submitted value as the depositor sent it, never replaced by the
    /// substitute: the two are shown together, since no second approver sees it.
    pub submitted: Option<&'a Value>,
    /// What the reviewer put in place of it, or `None` where they left it.
    pub substitute: Option<&'a Value>,
    pub decision: Option<Decision>,
    /// The reviewer's note to the depositor about this field, `None` where there is none.
    pub note: Option<&'a str>,
    pub changed: bool,
    /// Whether the submission carried this row's Accept over from the round it answers
    /// (`editor_core::review::RoundReview::carries`). Kept whatever the row's decision is now, so
    /// a row does not move while the reviewer decides it.
    pub carried: bool,
    /// Whether the submitted value differs from the one the round this submission answers handed
    /// back (`editor_core::review::RoundReview::changed`): what the depositor changed since.
    pub changed_since: bool,
}

impl<'a> ReviewRow<'a> {
    /// The value that would be committed if this row is accepted.
    fn outgoing(&self) -> Option<&Value> {
        self.substitute.or(self.submitted)
    }

    /// The registry's wording, falling back to the member's own name.
    fn label(&self) -> &str {
        self.registry.map_or_else(|| member_label(self.field), |field| field.label)
    }

    /// A row for a member neither side holds: unchanged, so it has no decision control, no editor
    /// and no part of the counts. The only way such a row is made.
    #[must_use]
    pub fn absent(field: &'a str) -> Self {
        Self {
            field,
            registry: editor_core::form::registry::field(field),
            published: None,
            submitted: None,
            substitute: None,
            decision: None,
            note: None,
            changed: false,
            carried: false,
            changed_since: false,
        }
    }

    /// The registry field the row's wording and tier come from. Unlike [`Self::registry`], the
    /// top-level `accessRights` resolves to its choice, which is never the row's control.
    fn member_field(&self) -> Option<&'static Field> {
        member_field(self.field)
    }

    /// Whether the value the row would commit is empty, by the rule the rail reads: the published
    /// value once reverted, otherwise the submitted one or the reviewer's substitute for it.
    fn is_empty(&self) -> bool {
        let committed = if self.decision == Some(Decision::Revert) {
            self.published
        } else {
            self.outgoing()
        };
        !committed.is_some_and(has_value)
    }

    /// Empty, and a field the project cannot be published without: flagged, and shown in the
    /// changed-only view too. Never a gate on approval.
    fn needed_before_publication(&self) -> bool {
        self.is_empty() && self.member_field().is_some_and(Field::needed_before_publication)
    }

    /// What the ids of the row's parts start with.
    fn prefix(&self) -> String {
        format!("review-{}", self.field)
    }

    /// The id of one of the row's parts: [`LABEL`], or the caption of a value.
    fn id(&self, part: &str) -> String {
        format!("{}-{part}", self.prefix())
    }

    /// One of the row's values, through [`read_value`].
    fn read(&self, view: &ReviewView<'_>, value: Option<&Value>, caption: &str) -> Markup {
        let shape = self.registry.and_then(|field| field.shape);
        read_value(shape, self.field, value, view.agents, &self.prefix(), caption)
    }
}

/// One proposed person or organisation, below the field diff. Not a [`ReviewRow`]:
/// a proposed entity is not a project field, and it has its own decision
/// vocabulary ([`ProposalDecision`], not [`Decision`]).
pub struct EntityRow<'a> {
    pub proposal: &'a EntityProposal,
    /// What the row and its decision legend call the entity: [`crate::entity::entity_labels`]'s,
    /// so two rows never read alike.
    pub label: String,
    /// The proposed entity, parsed from [`EntityProposal::payload`]. Owned:
    /// nothing else needs the parsed value to outlive this row.
    pub payload: Value,
    /// The published entity's body for a [`ProposalOperation::Change`]; `None` for
    /// a [`ProposalOperation::New`], which has nothing to compare against.
    pub published: Option<&'a Value>,
    /// Other projects, by their published shortcode, holding a live proposal for this same entity.
    /// Empty where nobody else has touched it.
    pub other_projects: &'a [String],
}

/// Everything one rendering of the diff surface needs.
pub struct ReviewView<'a> {
    /// As the URL spells it, which is what every control posts back to.
    pub shortcode: &'a str,
    /// The submission rendered, posted back under [`SUBMISSION`].
    pub submission: uuid::Uuid,
    pub project_name: Option<&'a str>,
    /// False for a local-only project: there is no published side, so there is
    /// nothing to revert to and no revert is offered.
    pub published: bool,
    pub submitted_by: Option<&'a str>,
    /// Already formatted.
    pub submitted_at: &'a str,
    /// Who holds the submission, `None` while nobody does.
    pub reviewer: Option<&'a str>,
    /// Whether the reader is the one holding it.
    pub held_by_viewer: bool,
    pub rows: &'a [ReviewRow<'a>],
    /// This submission's proposed entities, in submission order, rendered inside
    /// the same `<form>`: a proposal's decision has to arrive with a terminating
    /// action exactly as a field's does.
    pub entity_rows: &'a [EntityRow<'a>],
    pub filter: Filter,
    pub notice: Option<Notice<'a>>,
    /// The note as it stands, so a refused terminating action, or a save made while its prompt is
    /// open, does not throw away what the reviewer typed.
    pub note: &'a str,
    /// Which terminating control, if any, is asking for confirmation. All three
    /// are irreversible from this surface, so each asks once; the prompt is where
    /// the note becomes required.
    pub confirming: Option<&'a str>,
    /// Whether a request for changes may go without the general note, because every field marked
    /// Needs change has its own (`editor_core::review::field_notes_suffice`).
    pub general_note_optional: bool,
    /// Resolves the agent ids the in-place editor renders: the published people and
    /// organisations and this submission's proposed ones. `None` renders an id bare.
    pub agents: Option<&'a AgentScope<'a>>,
    /// The body a row action posted, which the in-place editors render their rows from. Set only
    /// by a row action's answer: a plain save, a prompt and a `GET` render from what is stored.
    pub posted: Option<&'a FormBody>,
    /// The field a row action just added a blank row to. Set only by a row action's answer, as
    /// [`Self::posted`] is.
    pub adding: Option<&'a str>,
    /// As on [`crate::form::widgets::Rows`]. Set only by a Remove's answer.
    pub removed: Option<(&'a str, usize)>,
}

impl ReviewView<'_> {
    fn action(&self) -> String {
        format!("{EDITOR}/review/{}", self.shortcode)
    }

    fn held_by_another(&self) -> bool {
        held_by_another(self.reviewer, self.held_by_viewer)
    }

    fn changed(&self) -> usize {
        self.rows.iter().filter(|row| row.changed).count()
    }

    /// Changed rows nobody has decided yet, counted over the view's rows as
    /// `editor_core::review::undecided` counts them over the diff.
    /// Approve is refused while this is non-zero: an undecided row ships bytes nobody looked at.
    /// "Accept all remaining" makes clearing it one click.
    fn undecided(&self) -> usize {
        self.rows.iter().filter(|row| row.changed && row.decision.is_none()).count()
    }

    fn decided(&self, decision: Decision) -> usize {
        self.rows
            .iter()
            .filter(|row| row.changed && row.decision == Some(decision))
            .count()
    }

    fn visible(&self) -> impl Iterator<Item = &ReviewRow<'_>> {
        self.rows
            .iter()
            .filter(move |row| self.filter == Filter::All || row.changed || row.needed_before_publication())
    }
}

/// The whole page: the submission's heading, then the region a save replaces.
pub fn page(view: &ReviewView<'_>) -> Markup {
    html! {
        div class="max-w-5xl py-8" { (heading(view)) (region(view)) }
    }
}

/// The summary, the status region and the diff form: everything a save can
/// change. The counts are inside because a save that left the tally stale would
/// be this surface's version of the section rail going stale.
pub fn region(view: &ReviewView<'_>) -> Markup {
    html! {
        section id=(REGION_ID) {
            (status(view))
            (unpublished_banner(view))
            (claim_banner(view))
            (summary(view))
            (diff_form(view))
        }
    }
}

fn heading(view: &ReviewView<'_>) -> Markup {
    html! {
        div class="mb-6" {
            p class="mb-2 text-sm" {
                a href=(editor_path!("/review")) class=(TEXT_LINK) { "Back to the review queue" }
            }
            @match view.project_name {
                Some(name) => {
                    h1 class={ (HEADING) " mb-1" } { (name) }
                    p class="font-mono text-sm text-neutral-600" { (view.shortcode) }
                }
                None => {
                    h1 class={ (HEADING) " mb-1" } { "Project " (view.shortcode) }
                }
            }
            p class="text-neutral-600 mt-2" {
                "Submitted by "
                @match view.submitted_by {
                    Some(name) => strong { (name) }
                    None => span class="italic" { "an account that has since been removed" }
                }
                " on "
                (view.submitted_at)
                "."
            }
        }
    }
}

/// The live region a save writes its outcome into.
///
/// Present from the first load and empty: an `aria-live` region announces a
/// change to content it already holds, and one morphed in with its text is
/// widely reported not to announce. `Warning` rather than `Danger` for a refusal:
/// `Danger` has `role="alert"`, an implicit assertive region, and screen readers
/// disagree on which politeness wins when nested. `sticky` because the batch
/// submit sits at the very bottom of the diff, so its notice would otherwise
/// arrive off-screen.
fn status(view: &ReviewView<'_>) -> Markup {
    html! {
        div class="empty:hidden sticky top-0 z-10" aria-live="polite" {
            @match view.notice {
                Some(Notice::Claimed) => {
                    ({
                        alert("You are now reviewing this submission.")
                            .variant(AlertVariant::Success)
                    })
                }
                Some(Notice::Refused(message)) => { (alert(message).variant(AlertVariant::Warning)) }
                Some(Notice::Saved(_)) => {}
                None => {}
            }
        }
    }
}

/// What a project with no published counterpart means for this review, stated
/// once at the top: it is a fact about the record, and a paragraph beside a
/// control is not part of its accessible description. Each row then shows the
/// submitted column alone.
fn unpublished_banner(view: &ReviewView<'_>) -> Markup {
    if view.published {
        return html! {};
    }
    html! {
        ({
            alert(
                    "This project is not published yet, so there is no published value to go back to and Revert is \
                 not offered. You can change any decision until you finish the review.",
                )
                .variant(AlertVariant::Info)
                .title("Nothing published to compare against")
        })
    }
}

/// Whether another reviewer holds the submission, from who holds it (`None` while nobody does) and
/// whether that is the reader. The page then shows the take-over banner and renders no autosave,
/// and `act` refuses an autosave from that reader: the two halves of one rule, so both read this.
pub(crate) fn held_by_another(holder: Option<&str>, held_by_viewer: bool) -> bool {
    holder.is_some() && !held_by_viewer
}

/// Who holds the submission, and the way to take it over. Visible rather than
/// blocking: there is no lock, but a reader who does not hold it has no autosave, so a
/// change there is saved only by Enter or after the take-over, either of which claims it,
/// and the last explicit save wins. A lock would need a release path and a stale-lock
/// timeout.
fn claim_banner(view: &ReviewView<'_>) -> Markup {
    let Some(reviewer) = view.reviewer.filter(|_| view.held_by_another()) else {
        return html! {};
    };
    let message = format!(
        "{reviewer} picked this submission up. You can read it, but a change here is not saved as you make it: take \
         it over to review it."
    );
    let take_over = html! {
        form
            method="post"
            action=(view.action())
            class="mt-2"
            data-on:submit=(datastar::post(view.action()).form())
        {
            input type="hidden" name=(INTENT) value=(CLAIM);
            // The filter travels with the take-over, as with the save.
            @if view.filter == Filter::All {
                input type="hidden" name=(SHOW) value=(SHOW_ALL);
            }
            (button("Take over the review").button_type(ButtonType::Submit))
        }
    };
    let body = html! {
        p { (message) }
        (take_over)
    };
    html! {
        ({
            alert(body)
                .variant(AlertVariant::Warning)
                .title("Somebody else is reviewing this")
        })
    }
}

/// The tally, and the control that switches between changed and all fields.
fn summary(view: &ReviewView<'_>) -> Markup {
    let changed = view.changed();
    let accepted = view.decided(Decision::Accept);
    let reverted = view.decided(Decision::Revert);
    let needs_change = view.decided(Decision::NeedsChange);
    let undecided = view.undecided();
    let (other, other_label) = match view.filter {
        Filter::Changed => (Filter::All, "Show every field"),
        Filter::All => (Filter::Changed, "Show only changed fields"),
    };
    let other_href = format!("{EDITOR}/review/{}{}", view.shortcode, other.query());
    html! {
        div class="flex flex-wrap items-center gap-4 mb-4" {
            p class="text-sm text-neutral-700" {
                strong { (accepted) " accepted" }
                @if undecided > 0 {
                    " · "
                    strong { (undecided) " to review" }
                }
                @if reverted > 0 {
                    " · "
                    strong { (reverted) " reverted" }
                }
                @if needs_change > 0 {
                    " · "
                    strong {
                        (needs_change)
                        ({
                            if needs_change == 1 {
                                " needs change"
                            } else {
                                " need change"
                            }
                        })
                    }
                }
                " of "
                (changed)
                (if changed == 1 { " change" } else { " changes" })
            }
            @if let Some(Notice::Saved(at)) = view.notice {
                p class="text-sm text-neutral-600" { "Saved at " (at) }
            }
            (link(other_label, other_href))
        }
    }
}

/// Opens every closed `<details>` around an invalid control, the "Edit" and a carried rows' group
/// holding it: a validation message on an input inside a closed `<details>` cannot be shown, so the
/// refused save would show nothing. `invalid` does not bubble, hence the capture phase. The form is
/// not `novalidate`, for the section form's reason (`pages::section`): a half-typed `type="date"`
/// would post empty and clear the date.
const OPEN_INVALID_EDIT: &str = "for (let d = evt.target.closest('details'); d; d = \
                                 d.parentElement?.closest('details')) d.setAttribute('open', '')";

/// After the Remove of a list's last row, focuses the "Edit" summary if the focus fell to the
/// body; while a row remains, `form::widgets::takes_focus` gives it the focus.
const FOCUS_SUMMARY_IF_LOST: &str =
    "(!document.activeElement || document.activeElement === document.body) && el.querySelector('summary')?.focus()";

const FINISH_ID: &str = "review-finish";

/// Keeps the finish panel's change events from the form's autosave. Not a filter in the autosave:
/// its debounce keeps only the last event, so a filtered panel change would drop a row's pending
/// save.
const FINISH_STOPS_CHANGE: &str = "evt.stopPropagation()";

const CARRIED_ID: &str = "review-carried";

/// Posts again once the form's fetch in flight has finished, when an autosave was held back for it.
/// The change event goes through the debounce, so it reads the form as that answer left it.
const AUTOSAVE_HELD: &str = "$_resave && !$_posting && ($_resave = false, el.dispatchEvent(new Event('change', \
                             {bubbles: true})))";

/// Every visible row, saved whenever one of them changes while nobody else holds the submission.
fn diff_form(view: &ReviewView<'_>) -> Markup {
    let action = view.action();
    let (carried, rows): (Vec<&ReviewRow<'_>>, Vec<&ReviewRow<'_>>) = view.visible().partition(|row| row.carried);
    // Nothing in the finish panel autosaves: its note belongs to the action it confirms, and the
    // panel stops its change events before they reach this listener ([`FINISH_STOPS_CHANGE`]).
    // While a post from the form is in flight the save is held for [`AUTOSAVE_HELD`]: posted then,
    // it would post back a row that post removes. The form is validated here, not by the fetch:
    // Datastar's form fetch refusing an invalid form never settles, which would leave `_posting`
    // set for good.
    let autosave = (!view.held_by_another()).then(|| {
        format!(
            "{AUTOSAVE_NOT_COMBOBOX} && ($_posting ? ($_resave = true) : el.reportValidity() && {})",
            datastar::post(&action).form()
        )
    });
    html! {
        // `#review-form` is also what main.css scopes the decision colours to.
        // contentType: 'form' posts urlencoded, which editor_core::form reads, and
        // Datastar sends no signals with it. The bundle calls preventDefault on a
        // form's submit, which discards the submitter's URL, so the post names it:
        // a row control posts its own `formaction`, every other submit falls back
        // to the form's action.
        form
            id="review-form"
            method="post"
            action=(action)
            class="flex flex-col gap-4"
            data-on:submit=(datastar::post(&action).submitter_first().form())
            data-on:invalid__capture=(OPEN_INVALID_EDIT)
            "data-on:change__debounce.1s"=[autosave]
            data-indicator:_posting
            data-signals:_resave="false"
            data-effect=(AUTOSAVE_HELD)
        {
            // Implicit submission (Enter in a text input or on a radio) presses the
            // form's first submit button in tree order, which would otherwise be a row
            // control, "Accept all remaining" or Approve, so this save comes first.
            button
                type="submit"
                name=(INTENT)
                value=(SAVE)
                class="sr-only"
                tabindex="-1"
                aria-hidden="true"
            { "Save review decisions" }
            input type="hidden" name=(SUBMISSION) value=(view.submission.to_string());
            // The filter travels with the save, or a reviewer looking at every field
            // is silently returned to the changed-only view.
            @if view.filter == Filter::All {
                input type="hidden" name=(SHOW) value=(SHOW_ALL);
            }
            @if view.changed() == 0 {
                p class="text-gray-600" {
                    "This submission changes nothing. Its values are identical to what is published."
                }
            }
            @for row in &rows { (diff_row(view, row)) }
            (carried_rows(view, &carried))
            @if view.changed() > 0 {
                div class="flex flex-wrap items-center gap-4 mt-2" {
                    // Outline, not Secondary: see "Request changes" in [`finish_choices`].
                    ({
                        button("Accept all remaining")
                            .variant(ButtonVariant::Outline)
                            .name_value(INTENT, ACCEPT_ALL)
                    })
                }
            }
            (entity_rows_section(view))
            (finish(view))
        }
    }
}

/// The rows whose Accept the submission carried over, in one disclosure after the others, inside
/// the form so their controls post with every save. Closed by default, the reader's opening
/// preserved; forced open while a row in it needs the reviewer, so a refusal naming that row never
/// points into a closed group. A forced render does not preserve `open`, so it reopens a group the
/// reader closed; the next render preserves it again, so the group stays open once the reason is
/// gone, until the reader closes it.
fn carried_rows(view: &ReviewView<'_>, rows: &[&ReviewRow<'_>]) -> Markup {
    if rows.is_empty() {
        return html! {};
    }
    let forced = rows.iter().any(|row| {
        row.decision != Some(Decision::Accept)
            || row.note.is_some()
            || editor(view, row).is_some_and(|(_, findings)| findings > 0)
    });
    html! {
        details
            id=(CARRIED_ID)
            class="rounded border border-neutral-200"
            open[forced]
            data-preserve-attr=[(!forced).then_some("open")]
        {
            summary class="cursor-pointer px-4 py-3 font-semibold text-primary-700" {
                "Accepted in the previous round ("
                (rows.len())
                ")"
            }
            div class="flex flex-col gap-4 px-4 pb-4" {
                @for row in rows { (diff_row(view, row)) }
            }
        }
    }
}

/// Every proposed entity on this submission, below the field diff and inside the same `<form>` as
/// the field rows — see [`ReviewView::entity_rows`] for why it cannot be a form of its own.
fn entity_rows_section(view: &ReviewView<'_>) -> Markup {
    if view.entity_rows.is_empty() {
        return html! {};
    }
    html! {
        div class="mt-8 flex flex-col gap-4" {
            h2 class="font-display font-semibold text-xl text-neutral-900" {
                "Proposed people and organisations"
            }
            @for row in view.entity_rows { (entity_row(row, view.agents)) }
        }
    }
}

fn entity_row(row: &EntityRow<'_>, agents: Option<&AgentScope<'_>>) -> Markup {
    let tone = match row.proposal.decision {
        None => RowTone::ToReview,
        Some(ProposalDecision::Accept) => RowTone::Accepted,
        Some(ProposalDecision::Reject) => RowTone::Neutral,
    };
    html! {
        div class=(tone.frame()) {
            div class=(tone.header()) {
                ({
                    badge(operation_label(row.proposal.operation))
                        .variant(BadgeVariant::Info)
                        .size(BadgeSize::Small)
                })
                strong { (row.label) }
                div class="ml-auto" { (entity_decision_control(row)) }
            }
            (cross_project_notice(row))
            @for member in entity_members(row.proposal.kind) {
                (entity_member_row(member, row, agents))
            }
        }
    }
}

fn operation_label(operation: ProposalOperation) -> &'static str {
    match operation {
        ProposalOperation::New => "New",
        ProposalOperation::Change => "Change",
    }
}

/// This kind's members: `editor_web::entity`'s field list plus `address` for an organisation,
/// which that module renders as a flat group and which has no shape; the review row only reads a
/// value, so `address` is one member like any other.
fn entity_members(kind: ProposalKind) -> Vec<EntityMember> {
    let mut members: Vec<EntityMember> = entity::fields_for(kind)
        .iter()
        .map(|field| EntityMember { label: field.label, member: field.id, shape: field.shape })
        .collect();
    if kind == ProposalKind::Organization {
        members.push(EntityMember {
            label: entity::ADDRESS_LABEL,
            member: entity::ADDRESS,
            shape: None,
        });
    }
    members
}

/// One proposed-entity member: its label, JSON key and shape.
struct EntityMember {
    label: &'static str,
    member: &'static str,
    shape: Option<Shape>,
}

/// One member: what is published beside what is proposed, read by the same renderer
/// [`row_values`] uses for a project field. A new entity has the proposed column alone, as an
/// unpublished project has the submitted one.
fn entity_member_row(entry: EntityMember, row: &EntityRow<'_>, agents: Option<&AgentScope<'_>>) -> Markup {
    let EntityMember { label, member, shape } = entry;
    let proposed = row.payload.get(member);
    let changed = row.published.is_some_and(|published| published.get(member) != proposed);
    let prefix = format!("{}-{member}", row.proposal.entity_id);
    let id = |part: &str| format!("{prefix}-{part}");
    let read = |value: Option<&Value>, caption: &str| read_value(shape, member, value, agents, &prefix, caption);
    let published = row.published.map(|published| read(published.get(member), PUBLISHED));
    let proposed = html! {
        p class=(VALUE_CAPTION) id=(id(PROPOSED)) { "Proposed" }
        div class=[changed.then_some(NEW_VALUE)] { (read(proposed, PROPOSED)) }
    };
    html! {
        div class="border-t border-neutral-200" {
            p class="px-4 pt-3 text-sm font-semibold" id=(id(LABEL)) { (label) }
            @if row.proposal.operation == ProposalOperation::New {
                div class=(VALUE_COLUMN) { (proposed) }
            } @else {
                div class=(VALUE_COLUMNS) {
                    div class=(VALUE_COLUMN) {
                        p class=(VALUE_CAPTION) id=(id(PUBLISHED)) { "Published" }
                        @match published {
                            Some(published) => {
                                div class=[changed.then_some(OLD_VALUE)] { (published) }
                            }
                            None => p class="italic text-neutral-600" { "Not published yet" }
                        }
                    }
                    div class=(SECOND_VALUE_COLUMN) { (proposed) }
                }
            }
        }
    }
}

/// Two projects may hold live proposals for one entity at once: the surface
/// names the other project rather than blocking, which would strand one project
/// on another's review. Whichever is approved last wins.
fn cross_project_notice(row: &EntityRow<'_>) -> Markup {
    if row.other_projects.is_empty() {
        return html! {};
    }
    let names = row.other_projects.join(", ");
    let message = format!(
        "Also proposed by {names}. Whichever project's proposal for this entity is approved last wins — the \
         other's change is silently replaced, with nothing here to say so once it happens."
    );
    html! {
        p   class="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-neutral-200 px-4 py-2 text-sm"
        {
            ({
                badge("Proposed by another project too")
                    .variant(BadgeVariant::Warning)
                    .size(BadgeSize::Small)
            })
            span { (message) }
        }
    }
}

/// Accept / reject / undecided for one proposal — [`ProposalDecision`]'s own vocabulary, not
/// [`Decision`]'s: a proposed entity has no published value to revert to, so the only honest
/// opposite of accepting one is rejecting it.
fn entity_decision_control(row: &EntityRow<'_>) -> Markup {
    let legend = format!("{} — decision", row.label);
    let selected = row.proposal.decision.map_or("", ProposalDecision::as_str);
    radio_group(format!("{ENTITY_DECISION_PREFIX}.{}", row.proposal.entity_id), legend)
        .segmented()
        .legend_hidden()
        .option(ProposalDecision::Accept.as_str(), "Accept")
        .option(ProposalDecision::Reject.as_str(), "Reject")
        .option("", "Not reviewed yet")
        .selected(selected)
        .build()
}

/// The three controls that end the review round, and the note they carry.
/// Inside the diff form: the note and every recorded decision have to arrive
/// with the action, or approving would ship the decisions as last saved rather
/// than as they stand on screen. Each asks once before writing; all three are
/// irreversible from here.
fn finish(view: &ReviewView<'_>) -> Markup {
    html! {
        div id=(FINISH_ID)
            class="mt-6 rounded border border-neutral-200 bg-white p-4 flex flex-col gap-4"
            data-on:change=(FINISH_STOPS_CHANGE)
        {
            h3 class="font-display font-semibold text-lg text-neutral-900" { "Finish this review" }
            @match view.confirming {
                Some(APPROVE) => (confirm_approve(view))
                Some(REQUEST_CHANGES) => (confirm_note(view, REQUEST_CHANGES))
                Some(REJECT) => (confirm_note(view, REJECT))
                _ => (finish_choices(view))
            }
        }
    }
}

/// The three verbs, each posting its own confirmation step.
fn finish_choices(view: &ReviewView<'_>) -> Markup {
    let undecided = view.undecided();
    html! {
        @if undecided > 0 {
            // Said before the control, so a reviewer can clear it in one click rather
            // than by being turned away.
            p class="text-sm text-neutral-600" {
                strong { (undecided) }
                (if undecided == 1 { " change has" } else { " changes have" })
                " no decision yet. Approving needs every change decided — "
                strong { "Accept all remaining" }
                " does the rest."
            }
        }
        div class="flex flex-wrap items-center gap-4" {
            ({
                button("Approve")
                    .variant(ButtonVariant::Primary)
                    .name_value(INTENT, APPROVE)
            })
            // Outline, not Secondary: beside a Primary button, Secondary reads as disabled (DEV-8512).
            ({
                button("Request changes")
                    .variant(ButtonVariant::Outline)
                    .name_value(INTENT, REQUEST_CHANGES)
            })
            // Outline, not a destructive variant Mosaic does not have: the confirmation
            // step and the "Yes, reject" label guard the action, and colour is never
            // the only signal.
            ({
                button("Reject")
                    .variant(ButtonVariant::Outline)
                    .name_value(INTENT, REJECT)
            })
        }
    }
}

/// Approve's confirmation. No note: an approval needs no explanation, and the
/// depositor is shown what changed rather than told about it.
fn confirm_approve(view: &ReviewView<'_>) -> Markup {
    let substituted = view.rows.iter().filter(|row| row.substitute.is_some()).count();
    html! {
        p {
            "Approving records this project for a pull request. The values below become what is committed, and \
             this submission leaves RDU's queue."
        }
        @if substituted > 0 {
            p class="text-sm text-neutral-600" {
                strong { (substituted) }
                (if substituted == 1 { " field carries" } else { " fields carry" })
                " a value you put in place of the depositor's. They are shown it on their own form — there is no \
                 second approver, so nothing else would."
            }
        }
        (confirm_buttons("Yes, approve", APPROVE))
    }
}

/// Request-changes' and reject's confirmation, with the general note, enforced on the server only:
/// always required for reject, for request-changes unless every Needs change field has its own.
/// The control carries no `required`: the vendored
/// Datastar 1.0.2's form fetch runs `checkValidity()` itself and ignores a
/// submitter's `formnovalidate`, so an empty required note would block "Not now"
/// and every autosave too. `aria-required` and the hint say whether the note is required. For
/// reject it is the whole signal, since the submission is discarded and notifications are out of
/// scope.
fn confirm_note(view: &ReviewView<'_>, intent: &str) -> Markup {
    let (heading, label, action) = if intent == REJECT {
        (
            "Rejecting discards this submission. The published metadata is unchanged, and the depositor's draft is              kept — but their submission is gone, so this note is the only thing that will tell them why.",
            "Why this is being rejected",
            "Yes, reject",
        )
    } else {
        (
            "Requesting changes returns this project to the depositor as a draft. Fields you accepted stay as they              are until they submit again; everything else is theirs to edit.",
            "What the depositor needs to change",
            "Yes, request changes",
        )
    };
    let optional = intent == REQUEST_CHANGES && view.general_note_optional;
    let hint = if intent == REJECT {
        "The depositor reads this on their own form. It is required."
    } else if optional {
        "The depositor reads this on their own form. It is optional: every field you marked Needs change \
         has a note of its own."
    } else {
        "The depositor reads this on their own form. It is required, unless every field you mark Needs \
         change has a note of its own."
    };
    html! {
        p { (heading) }
        div class="field" {
            label class="field-label" for=(NOTE) { (label) }
            textarea
                class="field-input field-textarea"
                id=(NOTE)
                name=(NOTE)
                rows="4"
                aria-required=[(!optional).then_some("true")]
                aria-describedby="note-hint"
            { (view.note) }
            p class="field-hint" id="note-hint" { (hint) }
        }
        (confirm_buttons(action, intent))
    }
}

/// A confirmation's two buttons, and the prompt's intent under [`PROMPT`]. "Not now" is a save
/// that re-renders with the prompt gone.
fn confirm_buttons(label: &str, intent: &str) -> Markup {
    html! {
        input type="hidden" name=(CONFIRMED) value="1";
        input type="hidden" name=(PROMPT) value=(intent);
        div class="flex flex-wrap items-center gap-4" {
            (button(label).variant(ButtonVariant::Primary).name_value(INTENT, intent))
            ({
                button("Not now")
                    .variant(ButtonVariant::Secondary)
                    .name_value(INTENT, NOT_NOW)
            })
        }
    }
}

/// What the surface renders once the round is over: there is no submission
/// left to diff, so this is a confirmation and the way back to the queue.
#[must_use]
pub fn finished(project: Option<&str>, shortcode: &str, outcome: Finished) -> Markup {
    let (title, body) = match outcome {
        Finished::Approved => (
            "Approved",
            "This project is recorded for a pull request and has left the review queue. The depositor sees what \
             was approved, including anything you put in place of their values, on their own form.",
        ),
        Finished::ChangesRequested => (
            "Returned to the depositor",
            "The project is a draft again and the depositor can edit it. The notes are on their form, and the \
             fields you accepted stay as they are until they submit again.",
        ),
        Finished::Rejected => (
            "Rejected",
            "The submission is discarded and the published metadata is unchanged. The depositor's draft is kept, \
             and your note tells them why on their own form.",
        ),
    };
    html! {
        div class="max-w-5xl py-8" {
            h1 class={ (HEADING) " mb-1" } { (title) }
            p class="font-mono text-sm text-neutral-600 mb-4" {
                @if let Some(project) = project { (project) " · " }
                (shortcode)
            }
            p class="mb-4" { (body) }
            p {
                a href=(editor_path!("/review")) class=(TEXT_LINK) { "Back to the review queue" }
            }
        }
    }
}

/// One field: the header with its state, the two values, and the decision.
fn diff_row(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Markup {
    let tone = match (row.changed, row.decision) {
        (true, None) => RowTone::ToReview,
        (true, Some(Decision::Accept)) => RowTone::Accepted,
        (true, Some(Decision::NeedsChange)) => RowTone::NeedsChange,
        _ => RowTone::Neutral,
    };
    html! {
        div class=(tone.frame()) {
            div class=(tone.header()) {
                // The pill stays outside the label: the label's id names the row's values.
                strong id=(row.id(LABEL)) { (row.label()) }
                @if row.is_empty() {
                    @if let Some(field) = row.member_field() { (tier_pill(field)) }
                }
                @if row.needed_before_publication() {
                    ({
                        badge("Needed before publication")
                            .variant(BadgeVariant::Warning)
                            .size(BadgeSize::Small)
                            .build()
                    })
                }
                (row_state(row))
                @if row.changed_since {
                    ({
                        badge("Changed since the last round")
                            .variant(BadgeVariant::Info)
                            .size(BadgeSize::Small)
                            .build()
                    })
                }
                @if row.changed {
                    div class="ml-auto" { (decision_control(view, row)) }
                }
            }
            (row_values(view, row))
            @if row.changed { (note_disclosure(row)) }
        }
    }
}

/// The Field note to the depositor about one changed field, posted as
/// `field-note.{field}`. Forced open, as [`edit_disclosure`] is on a finding, only while the field
/// is marked Needs change and has no note yet, the one state in which the note is missing; every
/// other render preserves the reader's open state across the morph an autosave answers with, and
/// a note that exists is open on load.
fn note_disclosure(row: &ReviewRow<'_>) -> Markup {
    let forced = row.note.is_none() && row.decision == Some(Decision::NeedsChange);
    // The summary above says it visibly; the label adds the field, so the notes of a page are
    // told apart.
    let label = html! {
        span class="sr-only" { "Note for the depositor, " (row.label()) }
    };
    let control = textarea(format!("{FIELD_NOTE_PREFIX}.{}", row.field), label)
        .with_id(row.id(&format!("{FIELD_NOTE}-input")))
        .value(row.note.unwrap_or_default());
    html! {
        details
            id=(row.id(FIELD_NOTE))
            class="border-t border-neutral-100 px-4 py-2"
            open[forced || row.note.is_some()]
            data-preserve-attr=[(!forced).then_some("open")]
        {
            summary class="cursor-pointer py-1 text-sm font-semibold text-primary-700" {
                "Note for the depositor"
                span class="sr-only" { " " (row.label()) }
            }
            div class="mt-2" { (control) }
        }
    }
}

/// The badge naming where the row stands.
fn row_state(row: &ReviewRow<'_>) -> Markup {
    let (label, variant) = match (row.changed, row.decision, row.substitute.is_some()) {
        (false, _, _) => ("Unchanged", BadgeVariant::Secondary),
        (true, Some(Decision::Accept), true) => ("Accepted · edited", BadgeVariant::Success),
        (true, Some(Decision::Accept), false) => ("Accepted", BadgeVariant::Success),
        (true, Some(Decision::Revert), _) => ("Reverted — keeps published", BadgeVariant::Secondary),
        (true, Some(Decision::NeedsChange), _) => ("Needs change", BadgeVariant::Warning),
        (true, None, _) => ("Needs review", BadgeVariant::Primary),
    };
    badge(label).variant(variant).size(BadgeSize::Small).build()
}

/// The two columns: what is published, and what would be. A change still in play strikes the
/// published value through and marks the submitted one; a reverted row marks neither, since the
/// published value is the one it keeps. A project with nothing published has the submitted
/// column alone, which the banner above the rows explains.
fn row_values(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Markup {
    let marked = row.changed && row.decision != Some(Decision::Revert);
    let submitted = html! {
        p class=(VALUE_CAPTION) id=(row.id(SUBMITTED)) { "Submitted" }
        div class=[marked.then_some(NEW_VALUE)] { (submitted_side(view, row)) }
    };
    if !view.published {
        return html! {
            div class=(VALUE_COLUMN) { (submitted) }
        };
    }
    html! {
        div class=(VALUE_COLUMNS) {
            div class=(VALUE_COLUMN) {
                p class=(VALUE_CAPTION) id=(row.id(PUBLISHED)) { "Published" }
                div class=[marked.then_some(OLD_VALUE)] { (row.read(view, row.published, PUBLISHED)) }
            }
            div class=(SECOND_VALUE_COLUMN) { (submitted) }
        }
    }
}

/// The value that would be committed, as a reading, with the in-place editor behind "Edit" on a
/// changed row. A reverted row has no editor whatever its shape: a control that posts into a
/// decision it contradicts is a trap.
fn submitted_side(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Markup {
    let reverted = row.decision == Some(Decision::Revert);
    html! {
        (row.read(view, row.outgoing(), SUBMITTED))
        @if row.changed && !reverted { (edit_disclosure(view, row)) }
        @if !reverted { (submitted_original(view, row)) }
    }
}

/// The in-place editor, where the field has one, open when its value has a format finding. That
/// render does not preserve `open`, so it reopens an editor the reader closed; every other render
/// preserves the reader's open state across a morph, so an editor forced open stays open once the
/// finding is gone, until the reader closes it. A closed editor still posts, and the whole form is
/// checked for validity before every post, so an invalid input in it refuses every save on the page
/// until it is corrected; [`OPEN_INVALID_EDIT`] opens it so the refusal is visible.
/// `no_in_place_editor_carries_a_new_validity_constraint` pins the controls' constraints.
fn edit_disclosure(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Markup {
    let Some((control, findings)) = editor(view, row) else {
        return html! {};
    };
    let forced = findings > 0;
    // Only on the answer that removed the last row, so it is new in the morph and runs
    // (`docs/src/editor/rendering.md`, Datastar).
    let emptied = row.registry.is_some_and(|field| {
        let rows = Rows {
            removed: view.removed,
            posted: view.posted,
            ..Rows::default()
        };
        is_emptied(field, rows)
    });
    html! {
        details
            id=(row.id(EDIT))
            class="mt-2"
            open[forced]
            data-preserve-attr=[(!forced).then_some("open")]
            data-init=[emptied.then_some(FOCUS_SUMMARY_IF_LOST)]
        {
            summary class="cursor-pointer py-1 text-sm font-semibold text-primary-700" {
                "Edit"
                span class="sr-only" { " " (row.label()) }
            }
            div class="mt-2" { (control) }
        }
    }
}

/// What the depositor sent, beneath the reviewer's replacement, only where they
/// differ: no second approver sees a substituted value otherwise.
fn submitted_original(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Markup {
    if row.substitute.is_none() {
        return html! {};
    }
    html! {
        details class="mt-2 text-sm" {
            summary class="cursor-pointer py-1 text-neutral-700" {
                // The id names the value group beside the row's label, so it holds the caption alone.
                span id=(row.id(ORIGINAL)) { "What the depositor submitted" }
                span class="sr-only" { " " (row.label()) }
            }
            div class="mt-1" { (row.read(view, row.submitted, ORIGINAL)) }
        }
    }
}

/// The in-place editor for one row, with the number of format findings it shows: the form's own
/// control over the value that would be committed, not a second dispatch, which would diverge (a
/// date field rendered as free text, a character cap lost). The control posts under the field's
/// own name, so the appliers read a reviewer's edit as a depositor's. `None` exactly where the
/// depositor's form has no control for the field.
fn editor(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Option<(Markup, usize)> {
    let field = row.registry?;
    let shape = field.shape?;
    // A one-member draft holding what would be committed; set with Null removes
    // the member, so a cleared substitution renders empty as the form's does.
    let mut outgoing = ProjectDraft::default();
    if let Some(value) = row.outgoing() {
        outgoing.set(field.id, value.clone());
    }
    // The published side exempts a value already published from the length finding.
    let mut published = ProjectDraft::default();
    if let Some(value) = row.published {
        published.set(field.id, value.clone());
    }
    let findings = format::findings(std::iter::once(field), &outgoing, None, Some(&published));
    let action = format!("{EDITOR}/review/{}/fields", view.shortcode);
    let rows = Rows {
        format_findings: &findings,
        agents: view.agents,
        action: &action,
        posted: view.posted,
        submitted: view.posted,
        adding: view.adding,
        removed: view.removed,
        ..Default::default()
    };
    Some((control(field, &outgoing, shape, rows), findings.len()))
}

/// Accept / revert / needs change / undecided for one field. A radio group, not buttons: the
/// states have to be distinguishable and reversible, and a radio group
/// cannot be returned to unset, so "not reviewed yet" is a choice of its own.
/// Revert is absent where nothing is published.
fn decision_control(view: &ReviewView<'_>, row: &ReviewRow<'_>) -> Markup {
    let legend = format!("{} — decision", row.label());
    let selected = row.decision.map_or("", Decision::as_str);
    let mut group = radio_group(format!("{DECISION_PREFIX}.{}", row.field), legend)
        .segmented()
        .legend_hidden()
        .option(Decision::Accept.as_str(), "Accept")
        .selected(selected);
    if view.published {
        group = group.option(Decision::Revert.as_str(), "Revert");
    }
    group
        .option(Decision::NeedsChange.as_str(), "Needs change")
        .option("", "Not reviewed yet")
        .build()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn queue_row() -> QueueRow<'static> {
        QueueRow {
            shortcode: "0801d",
            project_name: Some("Bernoulli-Euler Online"),
            last_editor: Some("A Depositor"),
            submitted_at: "2026-09-03 08:15 UTC",
            reviewer: None,
            state: SubmissionState::Submitted,
        }
    }

    fn draft_row() -> DraftRow<'static> {
        DraftRow {
            shortcode: "080C",
            project_name: Some("Anton Webern"),
            last_editor: Some("A Depositor"),
            updated_at: "2026-09-02 11:00 UTC",
        }
    }

    static NAME: &str = "New name";
    static OLD_NAME: &str = "Old name";

    fn rows() -> Vec<ReviewRow<'static>> {
        static NEW: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!(NAME));
        static OLD: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!(OLD_NAME));
        static NEW_ABSTRACT: std::sync::LazyLock<Value> =
            std::sync::LazyLock::new(|| json!({ "en": "A new abstract.", "de": "Ein neues Abstract." }));
        static OLD_ABSTRACT: std::sync::LazyLock<Value> =
            std::sync::LazyLock::new(|| json!({ "en": "An old abstract." }));
        static UNCHANGED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!("0801d"));
        vec![
            ReviewRow {
                field: "name",
                registry: editor_core::form::registry::field("name"),
                published: Some(&OLD),
                submitted: Some(&NEW),
                substitute: None,
                decision: None,
                note: None,
                changed: true,
                carried: false,
                changed_since: false,
            },
            ReviewRow {
                field: "abstract",
                registry: editor_core::form::registry::field("abstract"),
                published: Some(&OLD_ABSTRACT),
                submitted: Some(&NEW_ABSTRACT),
                substitute: None,
                decision: None,
                note: None,
                changed: true,
                carried: false,
                changed_since: false,
            },
            ReviewRow {
                field: "shortcode",
                registry: editor_core::form::registry::field("shortcode"),
                published: Some(&UNCHANGED),
                submitted: Some(&UNCHANGED),
                substitute: None,
                decision: None,
                note: None,
                changed: false,
                carried: false,
                changed_since: false,
            },
        ]
    }

    fn view<'a>(rows: &'a [ReviewRow<'a>]) -> ReviewView<'a> {
        ReviewView {
            shortcode: "0801d",
            submission: uuid::Uuid::nil(),
            project_name: Some("Bernoulli-Euler Online"),
            published: true,
            submitted_by: Some("A Depositor"),
            submitted_at: "2026-09-03 08:15 UTC",
            reviewer: None,
            held_by_viewer: false,
            rows,
            entity_rows: &[],
            filter: Filter::Changed,
            notice: None,
            note: "",
            confirming: None,
            general_note_optional: false,
            agents: None,
            posted: None,
            adding: None,
            removed: None,
        }
    }

    /// A minimal proposal fixture. `id` and the timestamps are `Default::default()`:
    /// neither `uuid` nor `chrono` is a dependency of this crate, and nothing the
    /// surface renders reads them.
    fn an_entity_proposal(kind: ProposalKind, operation: ProposalOperation, entity_id: &str) -> EntityProposal {
        EntityProposal {
            id: Default::default(),
            shortcode: "0801d".to_string(),
            entity_id: entity_id.to_string(),
            kind,
            operation,
            payload: "{}".to_string(),
            status: editor_core::proposals::ProposalStatus::Submitted,
            decision: None,
            proposed_by: None,
            created_at: Default::default(),
            updated_at: Default::default(),
            decided_by: None,
            decided_at: None,
            retired_at: None,
        }
    }

    #[test]
    fn the_review_editor_offers_a_stored_snsf_discipline_as_a_select() {
        let submitted = json!([{ "en": "10404 Visual arts and Art history" }]);
        let row = ReviewRow {
            field: "disciplines",
            registry: editor_core::form::registry::field("disciplines"),
            published: None,
            submitted: Some(&submitted),
            substitute: None,
            decision: None,
            note: None,
            changed: true,
            carried: false,
            changed_since: false,
        };

        let (out, _) = editor(&view(&[]), &row).expect("an editable row");
        let out = out.into_string();

        assert!(
            out.contains(r#"id="disciplines.r0.snsf" name="disciplines.r0.snsf""#),
            "no select"
        );
        assert!(out.contains(r#"<option value="10404" selected>"#), "the code is not selected");
        assert!(!out.contains(".pick.q"), "a search box with no route behind it");
    }

    #[test]
    fn no_registry_field_id_begins_with_the_entity_decision_prefix() {
        // The collision ENTITY_DECISION_PREFIX's docs argue against, pinned.
        for section in editor_core::form::registry::sections_for(editor_core::form::registry::Audience::RduOnly) {
            for field in section.fields_for(editor_core::form::registry::Audience::RduOnly) {
                assert!(
                    !field.id.starts_with(ENTITY_DECISION_PREFIX),
                    "{} begins with the entity-decision prefix and would collide with a proposal's own \
                     decision key",
                    field.id
                );
            }
        }
    }

    #[test]
    fn a_new_proposal_shows_only_the_proposed_side() {
        // The same situation an unpublished project is in: there is no published value to compare
        // against, so the row has no "Published" column at all.
        let proposal = an_entity_proposal(ProposalKind::Person, ProposalOperation::New, "person-417");
        let payload =
            json!({"givenNames": ["Ada"], "familyNames": ["Lovelace"], "jobTitles": [], "email": "ada@example.org"});
        let row = EntityRow {
            proposal: &proposal,
            label: "Person person-417".to_string(),
            payload,
            published: None,
            other_projects: &[],
        };
        let out = entity_row(&row, None).into_string();
        assert!(out.contains("Person"), "{out}");
        assert!(out.contains("person-417"), "{out}");
        assert!(out.contains("ada@example.org"), "{out}");
        assert!(out.contains(">Proposed</p>"), "{out}");
        assert!(!out.contains(">Published</p>"), "{out}");
        assert!(!out.contains("Not published yet"), "{out}");
    }

    #[test]
    fn an_entity_row_names_the_entity_where_a_name_resolves_and_falls_back_to_kind_and_id() {
        let proposal = an_entity_proposal(ProposalKind::Person, ProposalOperation::New, "person-042");
        let named = EntityRow {
            proposal: &proposal,
            label: "Ada Lovelace (person)".to_string(),
            payload: json!({}),
            published: None,
            other_projects: &[],
        };
        let out = entity_row(&named, None).into_string();
        assert!(out.contains("<strong>Ada Lovelace (person)</strong>"), "{out}");
        assert!(out.contains("Ada Lovelace (person) — decision"), "{out}");
        assert!(!out.contains("Person person-042"), "{out}");

        let unnamed = EntityRow { label: "Person person-042".to_string(), ..named };
        let out = entity_row(&unnamed, None).into_string();
        assert!(out.contains("<strong>Person person-042</strong>"), "{out}");
        assert!(out.contains("Person person-042 — decision"), "{out}");
    }

    #[test]
    fn a_change_proposal_shows_the_published_value_beside_the_proposed_one() {
        let proposal = an_entity_proposal(ProposalKind::Organization, ProposalOperation::Change, "organization-008");
        let published = json!({"id": "organization-008", "name": "Old Name", "url": "https://old.example/"});
        let payload = json!({"name": "New Name", "url": "https://old.example/"});
        let row = EntityRow {
            proposal: &proposal,
            label: "Person person-417".to_string(),
            payload,
            published: Some(&published),
            other_projects: &[],
        };
        let out = entity_row(&row, None).into_string();
        assert!(out.contains("Old Name"), "{out}");
        assert!(out.contains("New Name"), "{out}");
        assert!(!out.contains("Not published yet"), "{out}");
    }

    #[test]
    fn a_proposal_offers_accept_reject_and_not_reviewed_yet_under_its_own_name() {
        let proposal = an_entity_proposal(ProposalKind::Person, ProposalOperation::New, "person-417");
        let row = EntityRow {
            proposal: &proposal,
            label: "Person person-417".to_string(),
            payload: json!({}),
            published: None,
            other_projects: &[],
        };
        let out = entity_row(&row, None).into_string();
        assert!(out.contains(r#"name="entity.person-417""#), "{out}");
        assert!(out.contains(r#"value="accept""#), "{out}");
        assert!(out.contains(r#"value="reject""#), "{out}");
        assert!(out.contains("Not reviewed yet"), "{out}");
    }

    #[test]
    fn the_cross_project_notice_appears_only_when_another_project_holds_a_live_proposal() {
        let proposal = an_entity_proposal(ProposalKind::Person, ProposalOperation::New, "person-417");
        let others = vec!["0803".to_string()];
        let row = EntityRow {
            proposal: &proposal,
            label: "Person person-417".to_string(),
            payload: json!({}),
            published: None,
            other_projects: &others,
        };
        let out = entity_row(&row, None).into_string();
        assert!(out.contains("0803"), "{out}");
        assert!(out.contains("Proposed by another project too"), "{out}");

        let alone = EntityRow {
            proposal: &proposal,
            label: "Person person-417".to_string(),
            payload: json!({}),
            published: None,
            other_projects: &[],
        };
        let out = entity_row(&alone, None).into_string();
        assert!(!out.contains("Proposed by another project too"), "{out}");
    }

    #[test]
    fn the_queue_shows_the_shortcode_the_depositor_and_when_it_was_submitted() {
        let out = queue(&[queue_row()], &[draft_row()]).into_string();
        assert!(out.contains("0801d"), "{out}");
        assert!(out.contains("A Depositor"), "{out}");
        assert!(out.contains("2026-09-03 08:15 UTC"), "{out}");
    }

    #[test]
    fn the_queue_lists_drafts_as_well_as_submissions() {
        let out = queue(&[], &[draft_row()]).into_string();
        assert!(out.contains("Drafts in progress"), "{out}");
        assert!(out.contains(r#"href="/editor/projects/080C""#), "{out}");
        assert!(out.contains("No submissions are waiting for review"), "{out}");
    }

    #[test]
    fn a_project_name_renders_the_same_in_both_tables() {
        let mut pending = queue_row();
        pending.shortcode = "0801d";
        let mut draft = draft_row();
        draft.shortcode = "0801d";
        draft.project_name = pending.project_name;
        let cell = project_cell("0801d", pending.project_name).into_string();
        assert!(cell.contains(r#"href="/editor/projects/0801d""#), "{cell}");
        assert!(cell.contains("Bernoulli-Euler Online"), "{cell}");
        assert!(!cell.contains("aria-label"), "{cell}");
        assert!(pending_row(&pending).into_string().contains(&cell));
        assert!(super::draft_row(&draft).into_string().contains(&cell));
    }

    #[test]
    fn a_project_missing_from_the_published_set_is_italic_inside_the_link_in_both_tables() {
        let mut pending = queue_row();
        pending.project_name = None;
        let mut draft = draft_row();
        draft.shortcode = pending.shortcode;
        draft.project_name = None;
        let cell = project_cell("0801d", None).into_string();
        assert!(cell.contains(r#"href="/editor/projects/0801d""#), "{cell}");
        assert!(
            cell.contains(r#"<span class="italic">Not published yet (0801d)</span>"#),
            "{cell}"
        );
        assert!(pending_row(&pending).into_string().contains(&cell));
        assert!(super::draft_row(&draft).into_string().contains(&cell));
    }

    #[test]
    fn opening_a_submission_is_a_post_and_not_a_link() {
        let out = queue(&[queue_row()], &[]).into_string();
        assert!(out.contains(r#"<form method="post" action="/editor/review/0801d""#), "{out}");
        assert!(out.contains(r#"value="open""#), "{out}");
        assert!(out.contains(r#"data-on:submit="@post('/editor/review/0801d'"#), "{out}");
        assert!(!out.contains(r#"<a href="/editor/review/0801d""#), "{out}");
        assert!(out.contains("btn-compact"), "the queue's control is compact: {out}");
    }

    #[test]
    fn a_submission_somebody_holds_says_who_has_it() {
        let mut row = queue_row();
        row.state = SubmissionState::InReview;
        row.reviewer = Some("A Reviewer");
        let out = queue(&[row], &[]).into_string();
        assert!(out.contains("With A Reviewer"), "{out}");
        assert!(out.contains("Open"), "{out}");
    }

    #[test]
    fn a_removed_account_reads_as_removed_rather_than_blank() {
        // The row outlives its author by design; an empty cell reads as a bug.
        let mut row = queue_row();
        row.last_editor = None;
        let out = queue(&[row], &[]).into_string();
        assert!(out.contains("Account removed"), "{out}");
    }

    #[test]
    fn the_diff_posts_the_whole_form_rather_than_one_request_per_field() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(out.contains(r#"action="/editor/review/0801d""#), "{out}");
        assert!(out.contains(r#"method="post""#), "{out}");
        assert_eq!(out.matches("<form").count(), 1, "one form, not one per row: {out}");
    }

    #[test]
    fn the_review_form_keeps_validation_and_opens_the_edit_of_an_invalid_control() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        let form = &out[out.find(r#"<form id="review-form""#).expect("the review form")..];
        let tag = &form[..form.find('>').expect("the form tag closes")];
        assert!(tag.contains("data-on:invalid__capture="), "{tag}");
        assert!(
            tag.contains("parentElement?.closest('details')"),
            "every enclosing disclosure opens, a carried rows' group included: {tag}"
        );
        assert!(!tag.contains("novalidate"), "{tag}");
    }

    #[test]
    fn the_carried_rows_open_only_while_one_of_them_needs_the_reviewer() {
        let group = |decision| {
            let mut rows = rows();
            rows[0].carried = true;
            rows[0].decision = decision;
            let out = page(&view(&rows)).into_string();
            let start = out.find(r#"<details id="review-carried""#).expect("the carried rows' group");
            let tag = &out[start..start + out[start..].find('>').expect("the tag closes")];
            tag.to_string()
        };

        let accepted = group(Some(Decision::Accept));
        assert!(!accepted.contains("open=") && !accepted.contains(" open"), "{accepted}");
        assert!(accepted.contains(r#"data-preserve-attr="open""#), "{accepted}");
        for decision in [None, Some(Decision::NeedsChange), Some(Decision::Revert)] {
            let tag = group(decision);
            assert!(tag.contains(" open"), "{decision:?}: {tag}");
            assert!(!tag.contains("data-preserve-attr"), "{decision:?}: {tag}");
        }
    }

    #[test]
    fn the_enhanced_path_posts_the_form_body_rather_than_signals() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(
            out.contains(
                r#"data-on:submit="@post(evt.submitter?.formAction || '/editor/review/0801d', {contentType: 'form'})""#
            ),
            "{out}"
        );
        // Keyed plugin attributes use `:`; the hyphen form is inert.
        assert!(!out.contains("data-on-submit"), "{out}");
    }

    #[test]
    fn the_review_form_saves_on_change_outside_the_finish_panel_and_has_no_visible_save() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        let form = &out[out.find(r#"<form id="review-form""#).expect("the review form")..];
        let tag = &form[..form.find('>').expect("the form tag closes")];
        assert!(
            tag.contains(
                "data-on:change__debounce.1s=\"!evt.target.matches('[role=combobox]') &amp;&amp; ($_posting ? \
                 ($_resave = true) : el.reportValidity() &amp;&amp; @post('/editor/review/0801d', {contentType: 'form'}))\""
            ),
            "{tag}"
        );
        assert!(tag.contains("data-indicator:_posting"), "{tag}");
        assert!(tag.contains("data-effect=\"$_resave &amp;&amp; !$_posting"), "{tag}");
        let finish = &out[out.find(r#"id="review-finish""#).expect("the finish panel")..];
        let finish = &finish[..finish.find('>').expect("its tag closes")];
        assert!(finish.contains(r#"data-on:change="evt.stopPropagation()""#), "{finish}");
        // The one save left is the hidden first submit.
        assert_eq!(out.matches("Save review decisions").count(), 1, "{out}");
        let save = &out[..out.find(">Save review decisions<").expect("the hidden save")];
        let save = &save[save.rfind('<').expect("its tag")..];
        assert!(save.contains(r#"aria-hidden="true""#), "{save}");
    }

    #[test]
    fn with_no_in_place_editor_the_first_submit_is_still_a_save() {
        // Enter on a decision radio presses the first submit: without the save, "Accept all
        // remaining" would accept every undecided row.
        let mut rows = rows();
        for row in &mut rows {
            row.decision = Some(Decision::Revert);
        }
        let out = page(&view(&rows)).into_string();
        let form = &out[out.find(r#"id="review-form""#).expect("the review form")..];
        let first = &form[form.find(r#"type="submit""#).expect("a submit")..];
        assert!(first[..first.find('>').expect("its tag")].contains(r#"value="save""#), "{form}");
    }

    #[test]
    fn accept_all_is_a_named_submit_on_the_same_form() {
        // No formaction: a submit without one posts to the form's own action.
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(out.contains(r#"name="intent" value="save""#), "{out}");
        assert!(out.contains(r#"name="intent" value="accept-all""#), "{out}");
    }

    #[test]
    fn the_first_submit_in_the_review_form_is_a_save() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        let form = &out[out.find(r#"id="review-form""#).expect("the review form")..];
        let at = form.find(r#"type="submit""#).expect("a submit in the form");
        let start = form[..at].rfind('<').expect("the tag's start");
        let end = at + form[at..].find('>').expect("the tag's end");
        let tag = &form[start..end];
        assert!(tag.contains(r#"value="save""#), "{tag}");
        assert!(tag.contains(r#"tabindex="-1""#), "{tag}");
    }

    #[test]
    fn only_changed_fields_are_shown_by_default() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(out.contains("Name"), "{out}");
        assert!(!out.contains("Shortcode"), "{out}");
        assert!(out.contains("Show every field"), "{out}");
    }

    #[test]
    fn showing_every_field_includes_the_unchanged_ones_without_a_decision() {
        let rows = rows();
        let mut view = view(&rows);
        view.filter = Filter::All;
        let out = page(&view).into_string();
        assert!(out.contains("Shortcode"), "{out}");
        assert!(out.contains("Unchanged"), "{out}");
        assert!(!out.contains("decision.shortcode"), "{out}");
    }

    #[test]
    fn a_changed_field_offers_accept_revert_needs_change_and_not_reviewed_yet() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(out.contains(r#"name="decision.name""#), "{out}");
        assert!(out.contains(r#"value="accept""#), "{out}");
        assert!(out.contains(r#"value="revert""#), "{out}");
        assert!(out.contains(r#"value="needs_change""#), "{out}");
        assert!(out.contains("Not reviewed yet"), "{out}");
    }

    #[test]
    fn a_needs_change_row_is_badged_and_counted_apart_from_the_ones_to_review() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::NeedsChange);
        let out = page(&view(&rows)).into_string();
        assert!(out.contains("1 needs change"), "{out}");
        assert!(out.contains("1 to review"), "{out}");
        let row = diff_row(&view(&rows), &rows[0]).into_string();
        assert!(row.contains("Needs change"), "{row}");
        assert!(row.contains("bg-warning-50"), "{row}");
    }

    #[test]
    fn an_editable_field_posts_under_its_own_name() {
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(out.contains(r#"name="name""#), "{out}");
        assert!(out.contains(r#"value="New name""#), "{out}");
    }

    #[test]
    fn a_multilingual_field_posts_one_control_per_tag_on_either_side() {
        // The tags rendered are the ones the two sides carry, not a closed set:
        // a tag with no control posts nothing, and the map is rebuilt from the
        // body, so a language only the published value has would be dropped.
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        assert!(out.contains(r#"name="abstract.en""#), "{out}");
        assert!(out.contains(r#"name="abstract.de""#), "{out}");
    }

    #[test]
    fn a_reverted_field_renders_read_only() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::Revert);
        let out = page(&view(&rows)).into_string();
        assert!(out.contains("Reverted — keeps published"), "{out}");
        assert!(!out.contains(r#"name="name""#), "{out}");
    }

    #[test]
    fn a_substituted_value_is_shown_beside_what_the_depositor_sent() {
        let substitute = json!("A reviewer's wording");
        let mut rows = rows();
        rows[0].decision = Some(Decision::Accept);
        rows[0].substitute = Some(&substitute);
        let out = page(&view(&rows)).into_string();
        assert!(out.contains("Accepted · edited"), "{out}");
        assert!(out.contains("What the depositor submitted"), "{out}");
        assert!(out.contains("New name"), "{out}");
        assert!(out.contains(r#"value="A reviewer's wording""#), "{out}");
    }

    #[test]
    fn a_changed_editable_row_reads_as_text_with_its_control_behind_a_closed_edit() {
        let rows = rows();
        let out = diff_row(&view(&rows), &rows[0]).into_string();
        let disclosure = out
            .find(r#"<details id="review-name-edit" class="mt-2" data-preserve-attr="open">"#)
            .expect("a closed Edit disclosure that keeps the reader's state");
        assert!(
            out[disclosure..].contains(r#"Edit<span class="sr-only"> Name</span></summary>"#),
            "{out}"
        );
        let reading = out.find(">New name<").expect("the value as text");
        let control = out.find(r#"name="name""#).expect("the control");
        assert!(reading < disclosure && disclosure < control, "{out}");
    }

    #[test]
    fn an_outgoing_value_with_a_format_finding_opens_its_edit_and_does_not_preserve_it() {
        let published = json!({ "type": "Website", "url": "https://old.example/" });
        let submitted = json!({ "type": "Website", "url": "old.example" });
        let rows = [ReviewRow {
            field: "secondaryUrl",
            registry: editor_core::form::registry::field("secondaryUrl"),
            published: Some(&published),
            submitted: Some(&submitted),
            substitute: None,
            decision: None,
            note: None,
            changed: true,
            carried: false,
            changed_since: false,
        }];
        let out = diff_row(&view(&rows), &rows[0]).into_string();
        assert!(
            out.contains(r#"<details id="review-secondaryUrl-edit" class="mt-2" open>"#),
            "{out}"
        );
    }

    #[test]
    fn a_reverted_row_and_an_unchanged_row_have_no_edit() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::Revert);
        let reverted = diff_row(&view(&rows), &rows[0]).into_string();
        assert!(!reverted.contains(r#"id="review-name-edit""#), "{reverted}");
        let unchanged = diff_row(&view(&rows), &rows[2]).into_string();
        assert!(!unchanged.contains("<details"), "{unchanged}");
    }

    /// The `<details>` holding a row's field note, whole up to its summary.
    fn note_details(out: &str, field: &str) -> String {
        let start = out
            .find(&format!(r#"<details id="review-{field}-field-note""#))
            .unwrap_or_else(|| panic!("no note for {field}: {out}"));
        out[start..start + out[start..].find("<summary").expect("a summary")].to_string()
    }

    #[test]
    fn a_changed_row_has_a_closed_note_for_the_depositor_that_keeps_the_readers_open_state() {
        let rows = rows();
        let out = diff_row(&view(&rows), &rows[0]).into_string();
        let details = note_details(&out, "name");
        assert!(!details.contains(" open"), "{details}");
        assert!(details.contains(r#"data-preserve-attr="open""#), "{details}");
        assert!(out.contains(r#"name="field-note.name""#), "{out}");
        assert!(out.contains("Note for the depositor, Name"), "{out}");
        assert!(!out.contains("required"), "{out}");
    }

    #[test]
    fn a_needs_change_decision_with_no_note_forces_the_note_open() {
        let mut rows = rows();
        rows[1].decision = Some(Decision::NeedsChange);
        let details = note_details(&diff_row(&view(&rows), &rows[1]).into_string(), "abstract");
        assert!(details.contains(" open"), "{details}");
        assert!(!details.contains("data-preserve-attr"), "{details}");
    }

    #[test]
    fn a_written_note_opens_on_load_and_keeps_the_readers_open_state() {
        let mut rows = rows();
        rows[0].note = Some("Spell it as on the grant.");
        rows[1].note = Some("Say what the project is.");
        rows[1].decision = Some(Decision::NeedsChange);
        let view = view(&rows);
        for (row, field) in [(&rows[0], "name"), (&rows[1], "abstract")] {
            let details = note_details(&diff_row(&view, row).into_string(), field);
            assert!(details.contains(" open"), "{details}");
            assert!(details.contains(r#"data-preserve-attr="open""#), "{details}");
        }
        assert!(diff_row(&view, &rows[0]).into_string().contains("Spell it as on the grant."));
    }

    #[test]
    fn no_in_place_editor_carries_a_new_validity_constraint() {
        // The year's four-digit constraint is the one accepted: only a reviewer's own invalid
        // typing, in an editor they then close, can trip it. A blank row is added so a row field
        // renders its row's own inputs.
        let accepted = r#" pattern="[0-9]{4}" maxlength="4""#;
        let constraints = [
            " required",
            " pattern=",
            " maxlength=",
            " minlength=",
            " min=",
            " max=",
            r#"type="url""#,
            r#"type="email""#,
            r#"type="number""#,
        ];
        for field in editor_core::form::registry::FIELDS.iter().filter(|field| field.is_editable()) {
            let row = ReviewRow {
                field: field.id,
                registry: Some(field),
                published: None,
                submitted: None,
                substitute: None,
                decision: None,
                note: None,
                changed: true,
                carried: false,
                changed_since: false,
            };
            let mut view = view(&[]);
            view.adding = Some(field.id);
            let (out, _) = editor(&view, &row).expect("an editable field has an editor");
            let out = out.into_string().replace(accepted, "");
            for constraint in constraints {
                assert!(!out.contains(constraint), "{}: {constraint} in {out}", field.id);
            }
        }
    }

    #[test]
    fn the_depositors_original_is_named_by_the_field_as_well() {
        let substitute = json!("A reviewer's wording");
        let mut rows = rows();
        rows[0].substitute = Some(&substitute);
        let out = diff_row(&view(&rows), &rows[0]).into_string();
        assert!(
            out.contains(
                r#"<span id="review-name-original">What the depositor submitted</span><span class="sr-only"> Name</span>"#
            ),
            "{out}"
        );
    }

    #[test]
    fn an_unpublished_project_offers_no_revert_and_says_why() {
        let rows = rows();
        let mut view = view(&rows);
        view.published = false;
        view.project_name = None;
        let out = page(&view).into_string();
        assert_eq!(out.matches("Nothing published to compare against").count(), 1, "{out}");
        assert!(out.contains("Revert is not offered"), "{out}");
        assert!(!out.contains(r#"value="revert""#), "{out}");
        assert!(out.contains(r#"value="accept""#), "{out}");
        assert!(out.contains(r#"value="needs_change""#), "{out}");
    }

    #[test]
    fn only_a_published_projects_rows_have_a_published_column() {
        let rows = rows();
        let mut view = view(&rows);
        let published = diff_row(&view, &rows[0]).into_string();
        assert!(published.contains(">Published</p>"), "{published}");
        view.published = false;
        let unpublished = diff_row(&view, &rows[0]).into_string();
        assert!(!unpublished.contains(">Published</p>"), "{unpublished}");
        assert!(unpublished.contains(">Submitted</p>"), "{unpublished}");
    }

    #[test]
    fn a_second_reviewer_is_told_who_has_it_and_is_not_blocked() {
        let rows = rows();
        let mut view = view(&rows);
        view.reviewer = Some("Another Reviewer");
        let out = page(&view).into_string();
        assert!(out.contains("Another Reviewer picked this submission up"), "{out}");
        assert!(out.contains("Take over the review"), "{out}");
        assert!(out.contains(r#"value="accept""#), "{out}");
    }

    #[test]
    fn the_take_over_posts_enhanced_so_the_notice_can_render() {
        let rows = rows();
        let mut view = view(&rows);
        view.reviewer = Some("Another Reviewer");
        let out = page(&view).into_string();
        let take_over = out.split(r#"value="claim""#).next().expect("the take-over form").to_owned();
        let form_start = take_over.rfind("<form").expect("a form opens the take-over");
        assert!(
            take_over[form_start..]
                .contains(r#"data-on:submit="@post('/editor/review/0801d', {contentType: 'form'})""#),
            "{out}"
        );
    }

    #[test]
    fn a_note_prompt_does_not_make_the_browser_require_the_note() {
        let rows = rows();
        for intent in [REJECT, REQUEST_CHANGES] {
            let mut view = view(&rows);
            view.confirming = Some(intent);
            let out = page(&view).into_string();
            let tag = out
                .split("<textarea")
                .skip(1)
                .map(|rest| &rest[..rest.find('>').expect("the tag closes")])
                .find(|tag| tag.contains(&format!(r#"name="{NOTE}""#)))
                .expect("the prompt renders the note");
            assert!(!tag.split_whitespace().any(|attribute| attribute == "required"), "{tag}");
            assert!(tag.contains(r#"aria-required="true""#), "{tag}");
        }
    }

    #[test]
    fn the_request_changes_note_is_optional_once_every_needs_change_field_has_its_own() {
        let rows = rows();
        let mut view = view(&rows);
        view.general_note_optional = true;
        let note_tag = |out: &str| {
            let name = out.find(&format!(r#"name="{NOTE}""#)).expect("the prompt renders the note");
            let start = out[..name].rfind("<textarea").expect("its tag");
            out[start..name + out[name..].find('>').expect("the tag closes")].to_string()
        };

        view.confirming = Some(REQUEST_CHANGES);
        let out = page(&view).into_string();
        assert!(!note_tag(&out).contains("aria-required"), "{out}");
        assert!(out.contains("It is optional"), "{out}");

        // Reject's note stays required: it is all the depositor is told.
        view.confirming = Some(REJECT);
        let out = page(&view).into_string();
        assert!(note_tag(&out).contains(r#"aria-required="true""#), "{out}");
        assert!(!out.contains("It is optional"), "{out}");
    }

    #[test]
    fn the_form_autosaves_for_the_holder_and_not_while_somebody_else_holds_it() {
        let autosaves = |reviewer: Option<&str>, held_by_viewer: bool| {
            let rows = rows();
            let mut view = view(&rows);
            view.reviewer = reviewer;
            view.held_by_viewer = held_by_viewer;
            let out = page(&view).into_string();
            let form = &out[out.find(r#"<form id="review-form""#).expect("the review form")..];
            form[..form.find('>').expect("the form tag closes")].contains("data-on:change__debounce.1s")
        };
        assert!(autosaves(Some("The Viewer"), true), "the holder");
        assert!(autosaves(None, false), "nobody holds it");
        assert!(!autosaves(Some("Another Reviewer"), false), "somebody else holds it");
    }

    #[test]
    fn the_holder_is_not_told_somebody_else_has_it() {
        let rows = rows();
        let mut view = view(&rows);
        view.reviewer = Some("The Viewer");
        view.held_by_viewer = true;
        let out = page(&view).into_string();
        assert!(!out.contains("Take over the review"), "{out}");
    }

    #[test]
    fn the_tally_counts_the_changed_rows_only() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::Accept);
        let out = page(&view(&rows)).into_string();
        assert!(out.contains("1 accepted"), "{out}");
        assert!(out.contains("1 to review"), "{out}");
        assert!(out.contains("of 2 changes"), "{out}");
    }

    /// An unchanged row with the same value on both sides, `None` where neither side holds the
    /// member, as the handler appends it.
    fn an_unchanged_row(field: &'static str, value: Option<&'static Value>) -> ReviewRow<'static> {
        ReviewRow {
            published: value,
            submitted: value,
            ..ReviewRow::absent(field)
        }
    }

    #[test]
    fn a_field_neither_side_holds_is_flagged_in_both_filters_with_no_decision() {
        let rows = [an_unchanged_row("contactPoint", None)];
        for filter in [Filter::Changed, Filter::All] {
            let mut view = view(&rows);
            view.filter = filter;
            let out = page(&view).into_string();
            assert!(out.contains(r#"id="review-contactPoint-label""#), "{filter:?}: {out}");
            assert!(out.contains("Recommended"), "{filter:?}: {out}");
            assert!(out.contains("Not set"), "{filter:?}: {out}");
            assert!(out.contains("Needed before publication"), "{filter:?}: {out}");
            assert!(out.contains("badge-warning"), "{filter:?}: {out}");
            assert!(!out.contains("decision.contactPoint"), "{filter:?}: {out}");
            assert!(!out.contains(r#"id="review-contactPoint-edit""#), "{filter:?}: {out}");
            // Shown beside the flagged row: the note counts changes, not visible rows.
            assert!(
                out.contains("This submission changes nothing. Its values are identical to what is published."),
                "{filter:?}: {out}"
            );
        }
    }

    #[test]
    fn an_empty_list_on_both_sides_is_flagged_in_the_changed_only_view() {
        static EMPTY: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!([]));
        let rows = [an_unchanged_row("contactPoint", Some(&EMPTY))];
        let out = page(&view(&rows)).into_string();
        assert!(out.contains(r#"id="review-contactPoint-label""#), "{out}");
        assert!(out.contains("Recommended"), "{out}");
        assert!(out.contains("Not set"), "{out}");
        assert!(out.contains("Needed before publication"), "{out}");
    }

    #[test]
    fn an_empty_optional_field_shows_only_under_every_field_with_its_tier() {
        let rows = [an_unchanged_row("alternativeNames", None)];
        let out = page(&view(&rows)).into_string();
        assert!(!out.contains(r#"id="review-alternativeNames-label""#), "{out}");

        let mut view = view(&rows);
        view.filter = Filter::All;
        let out = page(&view).into_string();
        assert!(out.contains(r#"id="review-alternativeNames-label""#), "{out}");
        assert!(out.contains("Optional"), "{out}");
        assert!(out.contains("Not set"), "{out}");
        assert!(!out.contains("Needed before publication"), "{out}");
    }

    #[test]
    fn a_cleared_field_keeps_its_tier_out_of_the_name_of_the_published_value() {
        static PUBLISHED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!(["person-001"]));
        static CLEARED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!([]));
        let rows = [ReviewRow {
            published: Some(&PUBLISHED),
            submitted: Some(&CLEARED),
            note: None,
            changed: true,
            carried: false,
            changed_since: false,
            ..ReviewRow::absent("contactPoint")
        }];
        let out = page(&view(&rows)).into_string();
        assert!(
            out.contains(r#"<strong id="review-contactPoint-label">Contact point</strong>"#),
            "{out}"
        );
        assert!(out.contains("Recommended"), "{out}");
        assert!(out.contains("Needed before publication"), "{out}");
    }

    #[test]
    fn a_reverted_row_is_empty_by_the_published_value_it_keeps() {
        static FILLED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!(["person-001"]));
        static CLEARED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!([]));
        let reverted = |published, submitted| ReviewRow {
            published: Some(published),
            submitted: Some(submitted),
            note: None,
            changed: true,
            carried: false,
            changed_since: false,
            decision: Some(Decision::Revert),
            ..ReviewRow::absent("contactPoint")
        };

        let rows = [reverted(&*FILLED, &*CLEARED)];
        let out = page(&view(&rows)).into_string();
        assert!(!out.contains("Recommended"), "{out}");
        assert!(!out.contains("Needed before publication"), "{out}");

        let rows = [reverted(&*CLEARED, &*FILLED)];
        let out = page(&view(&rows)).into_string();
        assert!(out.contains("Recommended"), "{out}");
        assert!(out.contains("Needed before publication"), "{out}");
    }

    #[test]
    fn a_row_holding_a_value_shows_no_tier_and_no_flag() {
        static CONTACT: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!(["person-001"]));
        let rows = [an_unchanged_row("contactPoint", Some(&CONTACT))];
        let mut view = view(&rows);
        view.filter = Filter::All;
        let out = page(&view).into_string();
        assert!(out.contains(r#"id="review-contactPoint-label""#), "{out}");
        assert!(!out.contains("Recommended"), "{out}");
        assert!(!out.contains("Needed before publication"), "{out}");
    }

    #[test]
    fn the_empty_field_rows_add_nothing_to_the_counts() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::Accept);
        rows.push(an_unchanged_row("contactPoint", None));
        rows.push(an_unchanged_row("provenance", None));
        for filter in [Filter::Changed, Filter::All] {
            let mut view = view(&rows);
            view.filter = filter;
            let out = page(&view).into_string();
            assert!(out.contains("1 accepted"), "{filter:?}: {out}");
            assert!(out.contains("1 to review"), "{filter:?}: {out}");
            assert!(out.contains("of 2 changes"), "{filter:?}: {out}");
        }
    }

    #[test]
    fn a_submission_changing_nothing_says_so_rather_than_rendering_an_empty_form() {
        let rows = rows();
        let unchanged: Vec<ReviewRow<'_>> = rows.into_iter().filter(|row| !row.changed).collect();
        let out = page(&view(&unchanged)).into_string();
        assert!(out.contains("This submission changes nothing"), "{out}");
        assert!(!out.contains("Accept all remaining"), "{out}");
    }

    #[test]
    fn the_status_region_is_present_and_empty_from_the_first_load() {
        let rows = rows();
        let out = region(&view(&rows)).into_string();
        assert!(
            out.contains(r#"<div class="empty:hidden sticky top-0 z-10" aria-live="polite"></div>"#),
            "{out}"
        );
    }

    #[test]
    fn a_save_shows_its_time_beside_the_tally_and_announces_nothing() {
        let rows = rows();
        let mut view = view(&rows);
        view.notice = Some(Notice::Saved("14:02 UTC"));
        let out = region(&view).into_string();
        assert!(
            out.contains(r#"<div class="empty:hidden sticky top-0 z-10" aria-live="polite"></div>"#),
            "{out}"
        );
        let summary = summary(&view).into_string();
        assert!(summary.contains("Saved at 14:02 UTC"), "{summary}");
    }

    #[test]
    fn a_refusal_is_a_warning_and_not_a_danger_alert() {
        let rows = rows();
        let mut view = view(&rows);
        view.notice = Some(Notice::Refused("Nothing was saved."));
        let out = region(&view).into_string();
        assert!(out.contains("alert-warning"), "{out}");
        assert!(!out.contains(r#"role="alert""#), "{out}");
    }

    #[test]
    fn a_waiting_submission_is_an_info_badge_and_not_a_warning() {
        let out = queue_status(&queue_row()).into_string();
        assert!(out.contains("Waiting"), "{out}");
        assert!(out.contains("badge-info"), "{out}");
        assert!(!out.contains("badge-warning"), "{out}");
    }

    #[test]
    fn a_reverted_row_marks_neither_value_as_replaced() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::Revert);
        let marked = |out: &str| out.contains("line-through") || out.contains("bg-success-50");
        assert!(!marked(&diff_row(&view(&rows), &rows[0]).into_string()));
        rows[0].decision = None;
        assert!(marked(&diff_row(&view(&rows), &rows[0]).into_string()));
    }

    #[test]
    fn every_decision_value_has_its_colour_in_the_editor_stylesheet() {
        let css = include_str!("../../../style/main.css");
        let values = [
            Decision::Accept.as_str(),
            Decision::Revert.as_str(),
            Decision::NeedsChange.as_str(),
            ProposalDecision::Accept.as_str(),
            ProposalDecision::Reject.as_str(),
        ];
        for value in values {
            assert!(css.contains(&format!("[value='{value}']")), "no colour for {value}");
        }
    }

    #[test]
    fn the_pending_value_has_its_neutral_mark_in_the_editor_stylesheet() {
        let css = include_str!("../../../style/main.css");
        assert!(
            css.contains("input[value='']) .field-choice-label::before"),
            "no mark for the pending value"
        );
        let rows = rows();
        let out = page(&view(&rows)).into_string();
        let pending = &out[..out.find(">Not reviewed yet<").expect("the pending option")];
        assert!(
            pending[pending.rfind("<input").expect("its radio")..].contains(r#"value="""#),
            "{out}"
        );
    }

    #[test]
    fn snapshot_the_review_queue() {
        insta::assert_snapshot!("review_queue", queue(&[queue_row()], &[draft_row()]).into_string());
    }

    #[test]
    fn snapshot_the_diff_surface_including_a_multi_language_field() {
        let rows = rows();
        insta::assert_snapshot!("review_diff", page(&view(&rows)).into_string());
    }

    #[test]
    fn snapshot_a_project_with_no_published_counterpart() {
        let rows = rows();
        let mut view = view(&rows);
        view.published = false;
        view.project_name = None;
        insta::assert_snapshot!("review_diff_unpublished", page(&view).into_string());
    }

    #[test]
    fn snapshot_a_saved_region_as_the_enhanced_path_sends_it() {
        let mut rows = rows();
        rows[0].decision = Some(Decision::Accept);
        let mut view = view(&rows);
        view.notice = Some(Notice::Saved("14:02 UTC"));
        insta::assert_snapshot!("review_diff_saved", region(&view).into_string());
    }

    fn agent_corpus() -> editor_core::agents::Agents {
        let dir = editor_core::checkout_dpe_data_dir();
        let (agents, errors) = editor_core::agents::Agents::load_from(&dir.join("persons"), &dir.join("organizations"));
        assert!(errors.is_empty(), "the committed agent set should load: {errors:?}");
        agents
    }

    #[test]
    fn a_proposed_entity_reads_as_text_with_its_affiliations_named() {
        let agents = agent_corpus();
        let scope = AgentScope::published_only(&agents);
        let organisation = scope.get("organization-008").expect("a corpus organisation").label.clone();
        let person = an_entity_proposal(ProposalKind::Person, ProposalOperation::New, "person-417");
        let person_row = EntityRow {
            proposal: &person,
            label: "Ada Lovelace (person)".to_string(),
            payload: json!({
                "givenNames": ["Ada", "Augusta"],
                "familyNames": ["Lovelace"],
                "affiliations": ["organization-008"],
                "sameAs": [{ "type": "ORCID", "url": "https://orcid.org/0000-0002-1825-0097" }]
            }),
            published: None,
            other_projects: &[],
        };
        let out = entity_row(&person_row, Some(&scope)).into_string();
        assert!(out.contains("Ada") && out.contains("Augusta"), "{out}");
        assert!(out.contains(&organisation), "{out}");
        assert!(!out.contains(">organization-008<"), "{out}");
        assert!(out.contains(r#"href="https://orcid.org/0000-0002-1825-0097""#), "{out}");
        assert!(
            out.contains(r#"aria-labelledby="person-417-givenNames-label person-417-givenNames-proposed""#),
            "{out}"
        );

        let org = an_entity_proposal(ProposalKind::Organization, ProposalOperation::New, "organization-900");
        let org_row = EntityRow {
            proposal: &org,
            label: "Basel Archive (organisation)".to_string(),
            payload: json!({
                "name": "Basel Archive",
                "address": { "street": "Rheinsprung 1", "postalCode": "4051", "locality": "Basel", "country": "Switzerland" }
            }),
            published: None,
            other_projects: &[],
        };
        let out = entity_row(&org_row, Some(&scope)).into_string();
        for shown in [
            "Street",
            "Rheinsprung 1",
            "Postal code",
            "4051",
            "Locality",
            "Basel",
            "Country",
            "Switzerland",
        ] {
            assert!(out.contains(shown), "{shown} in {out}");
        }
        assert!(
            out.find("Rheinsprung 1") < out.find("Switzerland"),
            "address members keep their order: {out}"
        );
        for absent in ["entries", "postalCode"] {
            assert!(!out.contains(absent), "{absent} in {out}");
        }
    }

    #[test]
    fn the_access_rights_row_is_labelled_access_rights_and_shows_the_choice() {
        let published = json!({ "accessRights": "Full Open Access" });
        let submitted = json!({ "accessRights": "Embargoed Access", "embargoDate": "2027-01-01" });
        let rows = [ReviewRow {
            field: "accessRights",
            registry: editor_core::form::registry::field("accessRights"),
            published: Some(&published),
            submitted: Some(&submitted),
            substitute: None,
            decision: None,
            note: None,
            changed: true,
            carried: false,
            changed_since: false,
        }];
        let out = page(&view(&rows)).into_string();
        assert!(
            out.contains(r#"<strong id="review-accessRights-label">Access rights</strong>"#),
            "{out}"
        );
        assert!(out.contains("Access rights — decision"), "{out}");
        assert!(out.contains("Full Open Access"), "{out}");
        assert!(out.contains("Embargoed Access"), "{out}");
        assert!(out.contains("Embargo release date"), "{out}");
        assert!(out.contains("2027-01-01"), "{out}");
        assert!(!out.contains(">accessRights<"), "{out}");
    }
}
