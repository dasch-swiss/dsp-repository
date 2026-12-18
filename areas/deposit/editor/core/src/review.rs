//! The field-by-field comparison RDU reviews a submission through, and the
//! per-field decisions it records.
//!
//! [`diff`] is a pure comparison of two drafts; [`ReviewState`] is what a
//! reviewer decided, stored beside the submission. Neither knows a field's
//! label. [`decisions`] reads a posted review body into a [`ReviewState`],
//! [`decided_draft`] applies it for an approval and [`returned`] for a request for changes,
//! [`approval`] runs the approve gates and [`returnable`] the request-changes gates.
//! [`carried_over`] seeds a resubmission with the Accepts of the [`previous_round`] it answers.
//! [`RoundReview`] is a finished round as the depositor's returned draft reads it.
//!
//! The comparison is over top-level members, not registry fields: enumerating
//! the registry would show a reviewer only the fields the form knows, so a
//! change arriving through any other path would be approved without being
//! displayed. The union of both sides is the diff's row set; the review page adds
//! a row of its own for each registry field neither side holds, which no gate or
//! count here sees. The only dotted registry ids are `accessRights.accessRights`
//! and `accessRights.embargoDate`, so top-level granularity loses no editable
//! field; a nested change shows as its parent member changing.
//!
//! "Changed" is equality of the stored `serde_json::Value`s. That is stricter
//! than the whitespace and CRLF forgiveness [`crate::form`] applies, and has to
//! be: those rules have already run by the time a submission exists, so a
//! difference that survives them is a real difference in what would be
//! committed, and hiding it would approve bytes nobody saw.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agents::{AgentScope, Agents};
use crate::draft::{DraftError, ProjectDraft};
use crate::form::format::{self, Finding};
use crate::form::obligation::is_satisfied;
use crate::form::registry::{self, sections_for, Audience, Field, Obligation};
use crate::form::submit::unresolved_agents;
use crate::form::{apply, FormBody};
use crate::proposals::{problems as proposal_problems, EntityProposal, ProposalDecision, ProposalProblem};
use crate::records::{ReviewOutcome, ReviewRound};

/// The name every decision control on the diff form posts under, before the
/// field id. Stated once, because the renderer and [`decisions`] both spell it.
pub const DECISION_PREFIX: &str = "decision";

/// The name a field's reviewer note posts under, before the field id, for the reason
/// [`DECISION_PREFIX`] is stated once. No registry id begins with it.
pub const FIELD_NOTE_PREFIX: &str = "field-note";

/// What a reviewer decided about one field.
///
/// Absent from [`ReviewState`] is the initial, undecided state. Not a variant:
/// "undecided" is the absence of a decision, and a stored form would be the same
/// thing written twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Take the submitted value, or the reviewer's substitute for it.
    Accept,
    /// Keep the published value. The submitted change is not applied.
    Revert,
    /// Send the field back to the depositor to fix, with the reviewer's substitute, if any, kept.
    /// Never approved: [`approval`] refuses while a field carries it.
    NeedsChange,
}

impl Decision {
    /// The stored form, and the value a decision control posts.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Revert => "revert",
            Self::NeedsChange => "needs_change",
        }
    }

    /// Parse a posted decision. `None` for anything else, including the empty
    /// value an undecided control posts, so an unknown posted decision leaves the
    /// field undecided rather than picking one.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "accept" => Some(Self::Accept),
            "revert" => Some(Self::Revert),
            "needs_change" => Some(Self::NeedsChange),
            _ => None,
        }
    }
}

/// One field's review: the decision, and the value a reviewer put in place of
/// the submitted one.
///
/// The substitute is kept here rather than written into the payload: the
/// depositor's own value has to be shown beside RDU's later, and with no second
/// approver nobody else would see the change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldReview {
    /// `None` while the field is still undecided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// The reviewer's replacement for the submitted value, or `None` where they
    /// left it alone.
    ///
    /// `Some(Value::Null)` is a reviewer clearing an `Option` field, a real
    /// substitution. With absence meaning "unchanged", `substitute.or(submitted)`
    /// could not express it.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub value: Option<Value>,
    /// The reviewer's note to the depositor about this field, trimmed; `None` when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A member that is present, `null` included, as `Some`. Plain `Option` reads a stored `null`
/// back as `None`, which turns a reviewer's clear into "left alone" on the next load.
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

impl FieldReview {
    /// Whether this entry says anything. An empty one is dropped rather than
    /// stored, since "decided nothing" and "never touched" are the same state.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.decision.is_none() && self.value.is_none() && self.note.is_none()
    }

    /// The reviewer's value as a returned draft applies it: an accepted or a Needs change field's
    /// substitute. An undecided field's is applied nowhere, and a revert discards it.
    #[must_use]
    pub fn substitution(&self) -> Option<&Value> {
        match self.decision {
            Some(Decision::Accept | Decision::NeedsChange) => self.value.as_ref(),
            Some(Decision::Revert) | None => None,
        }
    }
}

/// Every field decision on one submission.
///
/// Serializes as an object keyed by field id, which is what the
/// `submissions.review_state` column holds. A `BTreeMap` so the stored JSON is
/// stable across writes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReviewState {
    fields: BTreeMap<String, FieldReview>,
}

impl ReviewState {
    /// An empty state — no field decided, nothing substituted.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse a stored `review_state` column.
    ///
    /// A payload this build cannot read is an empty state and an error for the
    /// log, never a refusal: the reviewer can decide again, where a 500 would
    /// strand the submission.
    #[must_use]
    pub fn parse(stored: Option<&str>) -> (Self, Option<serde_json::Error>) {
        match stored {
            None => (Self::new(), None),
            Some(raw) => match serde_json::from_str(raw) {
                Ok(state) => (state, None),
                Err(error) => (Self::new(), Some(error)),
            },
        }
    }

    /// One field's review, or `None` where it has none.
    #[must_use]
    pub fn get(&self, field: &str) -> Option<&FieldReview> {
        self.fields.get(field)
    }

    /// One field's decision, `None` while it is undecided.
    #[must_use]
    pub fn decision(&self, field: &str) -> Option<Decision> {
        self.fields.get(field).and_then(|review| review.decision)
    }

    /// The reviewer's substitute for a field, `None` where they left the submitted value alone. The
    /// stored value whatever the decision; a returned draft applies only
    /// [`FieldReview::substitution`].
    #[must_use]
    pub fn substitute(&self, field: &str) -> Option<&Value> {
        self.fields.get(field).and_then(|review| review.value.as_ref())
    }

    /// The reviewer's note about a field, `None` where there is none.
    #[must_use]
    pub fn note(&self, field: &str) -> Option<&str> {
        self.fields.get(field).and_then(|review| review.note.as_deref())
    }

    /// Record one field's review. An entry that says nothing is removed rather
    /// than stored empty.
    pub fn set(&mut self, field: &str, review: FieldReview) {
        if review.is_empty() {
            self.fields.remove(field);
        } else {
            self.fields.insert(field.to_string(), review);
        }
    }

    /// How many of `fields` carry `decision`.
    #[must_use]
    pub fn count(&self, fields: &[String], decision: Decision) -> usize {
        fields.iter().filter(|field| self.decision(field) == Some(decision)).count()
    }

    /// Whether anything has been decided or substituted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Every field marked [`Decision::Accept`], in stored order: what [`carried_over`] may carry.
    /// The returned draft's lock reads [`RoundReview::accepts`].
    #[must_use]
    pub fn accepted_fields(&self) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|(_, review)| review.decision == Some(Decision::Accept))
            .map(|(field, _)| field.as_str())
            .collect()
    }
}

/// One field, as the review surface shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldDiff {
    /// The `ProjectRaw` member name. Also the key a decision and a substitute
    /// are stored under, and the name the in-place control posts under.
    pub field: String,
    /// What the published project holds, `None` for a member it does not have —
    /// and for *every* member when the project is not published at all, which
    /// the caller distinguishes by passing `None` for the whole published side.
    pub published: Option<Value>,
    /// What the submission holds, `None` for a member it dropped.
    pub submitted: Option<Value>,
}

impl FieldDiff {
    /// Whether the submission changes this field.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.published != self.submitted
    }

    /// Whether this row is a change the pull-request run would write: [`Self::changed`], and, for
    /// a project the published set carries, not a [`GIT_OWNED`](registry::GIT_OWNED) member,
    /// whose published copy is the one that counts. What Online detection and the submit gate's
    /// "nothing to review" refusal both count.
    #[must_use]
    pub fn counts_as_change(&self, published: bool) -> bool {
        self.changed() && !(published && registry::GIT_OWNED.contains(&self.field.as_str()))
    }
}

/// Compare a submission against the published project, member by member.
///
/// `published` is `None` for a project that exists only locally, which is not
/// a published project holding none of these members: there is no published
/// side to revert to, and the surface says so rather than offering a revert.
///
/// Order is the submission's own member order (`ProjectRaw`'s declaration
/// order, which the canonical writer emits), with members only the published
/// project has appended, so a member the submission dropped is still a row.
#[must_use]
pub fn diff(published: Option<&ProjectDraft>, submitted: &ProjectDraft) -> Vec<FieldDiff> {
    let mut rows: Vec<FieldDiff> = submitted
        .fields()
        .map(|field| FieldDiff {
            field: field.to_string(),
            published: published.and_then(|draft| draft.get(field)).cloned(),
            submitted: submitted.get(field).cloned(),
        })
        .collect();
    if let Some(published) = published {
        rows.extend(
            published
                .fields()
                .filter(|field| submitted.get(field).is_none())
                .map(|field| FieldDiff {
                    field: field.to_string(),
                    published: published.get(field).cloned(),
                    submitted: None,
                }),
        );
    }
    rows
}

/// The published side of `rows` as a draft, empty for a project that is not published.
#[must_use]
pub fn published_draft(rows: &[FieldDiff]) -> ProjectDraft {
    let mut published = ProjectDraft::default();
    for row in rows {
        if let Some(value) = &row.published {
            published.set(&row.field, value.clone());
        }
    }
    published
}

/// The submitted draft with every field decision applied: what an approval commits, and what
/// [`approval`]'s gates check. Checking the submitted draft instead would check a document that is
/// not what gets committed: a revert can remove a reference and a substitution can add one.
///
/// An accepted field takes the reviewer's substitute where there is one, and a reverted field goes
/// back to the published value; `submissions.payload` stays the depositor's own.
#[must_use]
pub fn decided_draft(submitted: &ProjectDraft, rows: &[FieldDiff], state: &ReviewState) -> ProjectDraft {
    let mut decided = submitted.clone();
    for row in rows.iter().filter(|row| row.changed()) {
        match state.decision(&row.field) {
            Some(Decision::Accept) => {
                if let Some(substitute) = state.substitute(&row.field) {
                    // `Null` is a reviewer clearing an optional field, which is
                    // a removal and not a stored null: the canonical writer
                    // strips nulls, so writing one would differ from what the
                    // depositor's own clear produces.
                    if substitute.is_null() {
                        decided.remove(&row.field);
                    } else {
                        decided.set(&row.field, substitute.clone());
                    }
                }
            }
            // Back to what is published. Absent there means the submission
            // added the member, so reverting removes it again.
            Some(Decision::Revert) => match row.published.as_ref() {
                Some(published) => decided.set(&row.field, published.clone()),
                None => {
                    decided.remove(&row.field);
                }
            },
            // Unreachable: an approval with an undecided or Needs change field is refused by
            // [`approval`]. Left as the submitted value rather than guessed at, so if
            // the guard ever regresses the record is at least what was sent.
            Some(Decision::NeedsChange) | None => {}
        }
    }
    decided
}

/// The draft a request for changes hands back: the submitted draft with the substitute of every
/// [`Decision::Accept`] and [`Decision::NeedsChange`] field applied.
///
/// A reverted field keeps the submitted value, unlike [`decided_draft`], which takes the published
/// one: the depositor's rewrite is what they rework.
#[must_use]
pub fn returned(submitted: &ProjectDraft, state: &ReviewState) -> ProjectDraft {
    let mut returned = submitted.clone();
    for (field, review) in &state.fields {
        if let Some(substitute) = review.substitution() {
            // A `Null` substitute, a reviewer's clear, removes the member (`ProjectDraft::set`).
            returned.set(field, substitute.clone());
        }
    }
    returned
}

/// The round a resubmission of the project answers, from its rounds newest first: the newest that
/// is not a withdrawal, when it asked for changes and recorded its submitted payload; `Ok(None)`
/// otherwise, which includes every round recorded before the payload was. The depositor's lock and
/// labels read the newest round instead, a withdrawal included.
///
/// A withdrawal is looked past: it takes the submission back without answering the round. What
/// keeps that safe is [`RoundReview::carries`]: a field edited after the withdrawal no longer holds
/// the returned value, and a field a newer withdrawn round decided otherwise than Accept (Revert or
/// Needs change, RDU having changed its mind on the submission the depositor took back) does not
/// carry.
///
/// # Errors
///
/// The round's stored payload or decisions, or a newer withdrawal's decisions, do not parse.
/// Unlike [`RoundReview::of`], which reads such a round as deciding nothing, this fails: a caller
/// logs it and carries nothing, never refusing the page, and the reviewer decides again.
pub fn previous_round(rounds: &[ReviewRound]) -> Result<Option<RoundReview>, serde_json::Error> {
    let Some(position) = rounds.iter().position(|round| round.outcome != ReviewOutcome::Withdrawn) else {
        return Ok(None);
    };
    let round = &rounds[position];
    if round.outcome != ReviewOutcome::ChangesRequested || round.submitted_payload.is_none() {
        return Ok(None);
    }
    let mut review = match RoundReview::of(round) {
        (_, Some(error)) => return Err(error),
        (review, None) => review,
    };
    for withdrawn in &rounds[..position] {
        let (state, error) = ReviewState::parse(withdrawn.review_state.as_deref());
        if let Some(error) = error {
            return Err(error);
        }
        let overruled = state
            .fields
            .into_iter()
            .filter(|(_, review)| matches!(review.decision, Some(Decision::Revert | Decision::NeedsChange)))
            .map(|(member, _)| member);
        review.overruled.extend(overruled);
    }
    Ok(Some(review))
}

/// The decisions a resubmission starts with: the Accepts of `previous` it carries
/// ([`RoundReview::carries`]).
///
/// The decision only, never a substitute or a note: the returned draft already holds an accepted
/// substitute, so the resubmitted value is it.
#[must_use]
pub fn carried_over(previous: &RoundReview, resubmitted: &ProjectDraft) -> ReviewState {
    let mut carried = ReviewState::new();
    for field in previous.state.accepted_fields() {
        if previous.carries(resubmitted, field) {
            let review = FieldReview { decision: Some(Decision::Accept), ..FieldReview::default() };
            carried.set(field, review);
        }
    }
    carried
}

/// The `ProjectRaw` member a registry id belongs to: its first segment, the rule
/// [`ProjectDraft::get`] follows for a dotted id. A [`ReviewState`] is keyed by member, so an
/// accepted `accessRights` reaches the `accessRights.embargoDate` control.
#[must_use]
pub fn member_of(field: &str) -> &str {
    field.split_once('.').map_or(field, |(member, _)| member)
}

/// What one finished round says about each member of the submission it ended: the one value the
/// depositor's form reads for the accepted-field lock ([`Self::accepts`]), every per-field label
/// and the round box, and carry-over reads through [`previous_round`].
///
/// Built from a round of any outcome, but only one that asked for changes hands a draft back
/// ([`Self::returns_draft`]); a caller locks and labels nothing for any other.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundReview {
    outcome: ReviewOutcome,
    state: ReviewState,
    /// `None` for a round recorded before its submitted payload was: such a round says what was
    /// decided, never what the depositor sent or got back.
    recorded: Option<Recorded>,
    /// Members a withdrawn round newer than this one decided otherwise than Accept, which
    /// [`Self::carries`] does not carry. Filled by [`previous_round`] only.
    overruled: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Recorded {
    submitted: ProjectDraft,
    /// [`returned`] over `submitted` and the round's decisions.
    returned: ProjectDraft,
}

/// One member's review in a [`RoundReview`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemberReview<'a> {
    pub decision: Option<Decision>,
    pub note: Option<&'a str>,
    /// RDU's value in place of the depositor's, as the returned draft applies it
    /// ([`FieldReview::substitution`]); `Some(Null)` is a clear.
    pub substitute: Option<&'a Value>,
    /// `None` for a round recorded before its submitted payload was.
    pub recorded: Option<RecordedValues<'a>>,
}

/// What the depositor submitted for one member, and what the round handed back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordedValues<'a> {
    pub submitted: Option<&'a Value>,
    pub returned: Option<&'a Value>,
}

impl RoundReview {
    /// Read a stored round.
    ///
    /// Decisions or a payload this build cannot parse read as none, with the error for the log,
    /// never a refusal: the depositor can still edit and resubmit. It fails open: a lock nobody can
    /// prove was given is not applied.
    #[must_use]
    pub fn of(round: &ReviewRound) -> (Self, Option<serde_json::Error>) {
        let (state, state_error) = ReviewState::parse(round.review_state.as_deref());
        let (recorded, payload_error) = match round.submitted_payload.as_deref().map(serde_json::from_str) {
            None => (None, None),
            Some(Ok(submitted)) => {
                let returned = returned(&submitted, &state);
                (Some(Recorded { submitted, returned }), None)
            }
            Some(Err(error)) => (None, Some(error)),
        };
        let review = Self {
            outcome: round.outcome,
            state,
            recorded,
            overruled: BTreeSet::new(),
        };
        (review, state_error.or(payload_error))
    }

    /// Whether the round handed the draft back, the one outcome whose decisions the depositor
    /// answers. A reject's or a withdrawal's decisions are moot, the submission they were recorded
    /// against being gone, and an approval's belong to work that has left the depositor's hands.
    #[must_use]
    pub fn returns_draft(&self) -> bool {
        self.outcome == ReviewOutcome::ChangesRequested
    }

    /// Whether the round recorded its submitted payload, without which nothing reads as
    /// changed by the depositor or by RDU.
    #[must_use]
    pub fn is_recorded(&self) -> bool {
        self.recorded.is_some()
    }

    /// The review of the member `field` belongs to ([`member_of`]), `None` where the round
    /// recorded nothing about it.
    #[must_use]
    pub fn field(&self, field: &str) -> Option<MemberReview<'_>> {
        let member = member_of(field);
        self.state.get(member).map(|review| self.member(member, review))
    }

    /// Every member the round recorded a review of, in stored order.
    pub fn members(&self) -> impl Iterator<Item = (&str, MemberReview<'_>)> {
        self.state
            .fields
            .iter()
            .map(|(member, review)| (member.as_str(), self.member(member, review)))
    }

    /// Every member RDU put its own value in place of.
    pub fn substitutions(&self) -> impl Iterator<Item = (&str, MemberReview<'_>)> {
        self.members().filter(|(_, review)| review.substitute.is_some())
    }

    /// Whether RDU accepted the member `field` belongs to.
    #[must_use]
    pub fn accepts(&self, field: &str) -> bool {
        self.state.decision(member_of(field)) == Some(Decision::Accept)
    }

    /// Whether `draft` no longer holds the member `field` belongs to as the round returned it.
    /// False for a round without its submitted payload, which cannot tell.
    #[must_use]
    pub fn changed(&self, draft: &ProjectDraft, field: &str) -> bool {
        self.as_returned(draft, field) == Some(false)
    }

    /// Whether `resubmitted` carries this round's Accept of the member `field` belongs to
    /// ([`carried_over`]): accepted, not decided otherwise by a newer withdrawn round
    /// ([`previous_round`]), and held exactly as returned. False for a round without its submitted
    /// payload.
    #[must_use]
    pub fn carries(&self, resubmitted: &ProjectDraft, field: &str) -> bool {
        self.accepts(field)
            && !self.overruled.contains(member_of(field))
            && self.as_returned(resubmitted, field) == Some(true)
    }

    /// The one comparison behind the depositor's "Changed", carry-over and the review page's
    /// "Changed since the last round": whether `draft` holds the member `field` belongs to as the
    /// round returned it, `None` for a round without its submitted payload.
    fn as_returned(&self, draft: &ProjectDraft, field: &str) -> Option<bool> {
        let member = member_of(field);
        self.recorded
            .as_ref()
            .map(|recorded| draft.get(member) == recorded.returned.get(member))
    }

    fn member<'a>(&'a self, member: &str, review: &'a FieldReview) -> MemberReview<'a> {
        MemberReview {
            decision: review.decision,
            note: review.note.as_deref(),
            substitute: review.substitution(),
            recorded: self.recorded.as_ref().map(|recorded| RecordedValues {
                submitted: recorded.submitted.get(member),
                returned: recorded.returned.get(member),
            }),
        }
    }
}

/// Read every decision, substitution and field note the body carries.
///
/// Only rows the submission actually changes are considered: an unchanged field
/// has no decision control rendered, so a decision naming one came from a
/// hand-built body, and honouring it would store a decision the surface can
/// never show.
///
/// A changed row whose `decision.{field}` key the body lacks is a row the page did not render, and
/// keeps its review from `stored` unchanged (`docs/src/editor/review.md`); `accept_all` accepts it
/// only while it has no stored decision.
#[must_use]
pub fn decisions(
    body: &FormBody,
    rows: &[FieldDiff],
    stored: &ReviewState,
    submitted: &ProjectDraft,
    accept_all: bool,
    published: bool,
) -> ReviewState {
    let mut state = ReviewState::new();
    for row in rows.iter().filter(|row| row.changed()) {
        let Some(posted) = body.get(&format!("{DECISION_PREFIX}.{}", row.field)) else {
            let mut kept = stored.get(&row.field).cloned().unwrap_or_default();
            if accept_all && kept.decision.is_none() {
                kept.decision = Some(Decision::Accept);
            }
            state.set(&row.field, kept);
            continue;
        };
        let decision = match Decision::parse(posted) {
            // A revert on a project with no published counterpart is a decision
            // the surface never offers, because there is nothing to revert *to*.
            // Stored anyway it renders "Reverted — keeps published" with no
            // published column beside it, in a radio group with no matching
            // option — so it shows as undecided and cannot be cleared.
            Some(Decision::Revert) if !published => None,
            Some(decision) => Some(decision),
            None if accept_all => Some(Decision::Accept),
            None => None,
        };
        // A reverted row renders read-only, so it posts no value control and
        // there is nothing to read — and reading one anyway would let a
        // hand-built body attach a substitute to a decision that discards it.
        let value = if decision == Some(Decision::Revert) {
            None
        } else {
            substitute(body, submitted, &row.field)
        };
        let note = body
            .get(&format!("{FIELD_NOTE_PREFIX}.{}", row.field))
            .map(str::trim)
            .filter(|note| !note.is_empty())
            .map(str::to_string);
        state.set(&row.field, FieldReview { decision, value, note });
    }
    state
}

/// What the reviewer put in place of the submitted value, or `None` where they
/// left it alone.
///
/// Runs the field's own applier over a clone of the submitted draft, so the reviewer's edit obeys
/// the rules a depositor's does (whitespace, newline encoding, a stored `MISSING` surviving an
/// empty submit). `Some(Value::Null)` is a reviewer clearing an optional field.
fn substitute(body: &FormBody, submitted: &ProjectDraft, field: &str) -> Option<Value> {
    let shape = registry::field(field).and_then(|field| field.shape)?;
    let mut edited = submitted.clone();
    apply(shape, body, &mut edited, field);
    let before = submitted.get(field);
    let after = edited.get(field);
    if before == after {
        return None;
    }
    Some(after.cloned().unwrap_or(Value::Null))
}

/// How many changed rows have no decision, whichever decisions exist: the count approve refuses
/// on, and every tally of decided rows is the changed rows less this.
#[must_use]
pub fn undecided(rows: &[FieldDiff], state: &ReviewState) -> usize {
    rows.iter()
        .filter(|row| row.changed() && state.decision(&row.field).is_none())
        .count()
}

/// The first approval gate a decided review failed, and what it found there.
#[derive(Debug)]
pub enum ApproveRefusal {
    /// Changed fields marked [`Decision::NeedsChange`], by field id.
    NeedsChange { fields: Vec<String> },
    /// Changed fields nobody decided.
    Undecided { count: usize },
    /// Proposed entities nobody decided.
    UndecidedProposal { count: usize },
    /// Fields referring to an entity this approval rejects or that does not exist, with the
    /// reference each holds.
    RejectedEntity(Vec<(&'static Field, String)>),
    /// Proposals this approval keeps whose payload the entity form's rules refuse.
    ProposalIncomplete(Vec<ProposalProblem>),
    /// Values in the decided draft without the format their kind needs, and values over their
    /// field's cap that the published project does not hold, RDU-only fields included.
    Format(Vec<Finding>),
    /// The decided draft is not a [`ProjectRaw`](shared_metadata::project::ProjectRaw).
    Unpublishable(DraftError),
}

/// Run the approval gates in order and return the first refusal. Call only for an approving
/// outcome: request-changes has its own gates ([`returnable`]), and reject commits nothing and
/// takes a submission in any state.
///
/// 1. no changed field is marked Needs change ([`ApproveRefusal::NeedsChange`]): the reviewer has
///    asked the depositor to fix it, which only a request for changes can send;
/// 2. every changed field is decided ([`ApproveRefusal::Undecided`]): approving an undecided change
///    commits bytes nobody looked at;
/// 3. every proposed entity is decided ([`ApproveRefusal::UndecidedProposal`]):
///    `editor_store::review_rounds` relies on this to leave an undecided proposal's own `approve()`
///    mapping `submitted` rather than guessed at;
/// 4. the decided draft refers to no rejected or unknown entity
///    ([`ApproveRefusal::RejectedEntity`]): nothing is stripped silently, RDU substitutes the
///    referencing fields or requests changes instead;
/// 5. every proposal this approval keeps passes the entity form's rules
///    ([`ApproveRefusal::ProposalIncomplete`]): the depositor can still edit a submitted proposal,
///    so the submit gate's check is not enough;
/// 6. every value of the decided draft has its format and is within its field's cap unless the
///    published project holds it ([`ApproveRefusal::Format`]), RDU-only fields included: the
///    depositor's submit skips those and nothing after approval checks them;
/// 7. the decided draft converts to a project file ([`ApproveRefusal::Unpublishable`]): a
///    permissive draft can pass every check above and still fail to become one.
///
/// `proposals` are the project's [`Submitted`](crate::proposals::ProposalStatus::Submitted) ones
/// with the decisions applied in memory, and `agents` the published store. The reference scope is
/// built from the proposals not being rejected, never by status: every one is still `Submitted`
/// until `ReviewRoundRepository::approve` runs (`docs/src/editor/entity-proposals.md`, "The
/// second gate has a trap").
///
/// # Errors
///
/// The first failing gate's [`ApproveRefusal`].
pub fn approval(
    submitted: &ProjectDraft,
    rows: &[FieldDiff],
    state: &ReviewState,
    proposals: &[EntityProposal],
    agents: &Agents,
) -> Result<(), ApproveRefusal> {
    let needs_change: Vec<String> = needs_change_rows(rows, state).map(|row| row.field.clone()).collect();
    if !needs_change.is_empty() {
        return Err(ApproveRefusal::NeedsChange { fields: needs_change });
    }
    let count = undecided(rows, state);
    if count > 0 {
        return Err(ApproveRefusal::Undecided { count });
    }

    let undecided_proposals = proposals.iter().filter(|proposal| proposal.decision.is_none()).count();
    if undecided_proposals > 0 {
        return Err(ApproveRefusal::UndecidedProposal { count: undecided_proposals });
    }

    let surviving: Vec<EntityProposal> = proposals
        .iter()
        .filter(|proposal| proposal.decision != Some(ProposalDecision::Reject))
        .cloned()
        .collect();
    let scope = AgentScope::with_proposals(agents, &surviving);
    let decided = decided_draft(submitted, rows, state);
    let dangling = unresolved_agents(Audience::RduOnly, &decided, &scope);
    if !dangling.is_empty() {
        return Err(ApproveRefusal::RejectedEntity(dangling));
    }

    let problems = proposal_problems(&surviving, |id| scope.published_body(id));
    if !problems.is_empty() {
        return Err(ApproveRefusal::ProposalIncomplete(problems));
    }

    let findings = review_findings(every_field(), &decided, rows);
    if !findings.is_empty() {
        return Err(ApproveRefusal::Format(findings));
    }

    decided.to_raw().map_err(ApproveRefusal::Unpublishable)?;
    Ok(())
}

/// Why a request for changes was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum ReturnRefusal {
    /// Changed fields nobody decided.
    Undecided { count: usize },
    /// Accepted fields, by id, whose returned value is a required value missing or has a format
    /// finding.
    AcceptedInvalid { fields: Vec<String> },
    /// No general note, and no field is marked Needs change.
    NoteRequired,
    /// No general note, and these Needs change fields, by id, have no note of their own.
    FieldNotesRequired { fields: Vec<String> },
}

/// Whether the field notes carry a request for changes without a general note: at least one
/// changed field is marked Needs change, and every such field has its own note.
#[must_use]
pub fn field_notes_suffice(rows: &[FieldDiff], state: &ReviewState) -> bool {
    let marked: Vec<&FieldDiff> = needs_change_rows(rows, state).collect();
    !marked.is_empty() && marked.iter().all(|row| state.note(&row.field).is_some())
}

/// The changed rows marked Needs change.
fn needs_change_rows<'a>(rows: &'a [FieldDiff], state: &'a ReviewState) -> impl Iterator<Item = &'a FieldDiff> {
    rows.iter()
        .filter(|row| row.changed() && state.decision(&row.field) == Some(Decision::NeedsChange))
}

/// Run the request-changes gates in order and return the first refusal.
///
/// 1. every changed field is decided ([`ReturnRefusal::Undecided`]): a field returned undecided
///    tells the depositor neither to keep it nor to fix it;
/// 2. every accepted field's value in the [`returned`] draft has no format finding, by the check
///    [`approval`] runs ([`review_findings`]), and is present where required
///    ([`ReturnRefusal::AcceptedInvalid`]): the accepted-field lock keeps a reviewer's invalid
///    substitute out of the depositor's reach, so their submit would refuse it and they could not
///    fix it;
/// 3. a general note is written, unless [`field_notes_suffice`] ([`ReturnRefusal::NoteRequired`],
///    [`ReturnRefusal::FieldNotesRequired`]): the notes are all the depositor is told about what to
///    fix.
///
/// # Errors
///
/// The first failing gate's [`ReturnRefusal`].
pub fn returnable(
    submitted: &ProjectDraft,
    rows: &[FieldDiff],
    state: &ReviewState,
    general_note: &str,
) -> Result<(), ReturnRefusal> {
    let count = undecided(rows, state);
    if count > 0 {
        return Err(ReturnRefusal::Undecided { count });
    }
    let invalid = invalid_accepted(submitted, rows, state);
    if !invalid.is_empty() {
        return Err(ReturnRefusal::AcceptedInvalid { fields: invalid });
    }
    if !general_note.trim().is_empty() {
        return Ok(());
    }
    let marked: Vec<&FieldDiff> = needs_change_rows(rows, state).collect();
    if marked.is_empty() {
        return Err(ReturnRefusal::NoteRequired);
    }
    let unnoted: Vec<String> = marked
        .into_iter()
        .filter(|row| state.note(&row.field).is_none())
        .map(|row| row.field.clone())
        .collect();
    if unnoted.is_empty() {
        Ok(())
    } else {
        Err(ReturnRefusal::FieldNotesRequired { fields: unnoted })
    }
}

/// Every field the form knows, RDU-only included: the review gates check all of them, since the
/// depositor's submit skips the RDU-only ones.
fn every_field() -> impl Iterator<Item = &'static Field> {
    sections_for(Audience::RduOnly).flat_map(|section| section.fields_for(Audience::RduOnly))
}

/// The format and length findings of `fields` in `draft`, a value the published project holds
/// never being too long: the check [`approval`] and [`returnable`] share.
fn review_findings(
    fields: impl Iterator<Item = &'static Field>,
    draft: &ProjectDraft,
    rows: &[FieldDiff],
) -> Vec<Finding> {
    format::findings(fields, draft, None, Some(&published_draft(rows)))
}

/// The accepted changed fields, by id in row order, whose value in the [`returned`] draft is a
/// required value missing or has a [`review_findings`] finding.
fn invalid_accepted(submitted: &ProjectDraft, rows: &[FieldDiff], state: &ReviewState) -> Vec<String> {
    let accepted = |member: &str| state.decision(member) == Some(Decision::Accept);
    if !rows.iter().any(|row| row.changed() && accepted(&row.field)) {
        return Vec::new();
    }
    let returned = returned(submitted, state);
    let fields = || every_field().filter(|field| accepted(member_of(field.id)));
    let mut faulty: BTreeSet<&str> = fields()
        .filter(|field| field.obligation == Some(Obligation::Required) && !is_satisfied(field, &returned))
        .map(|field| member_of(field.id))
        .collect();
    faulty.extend(
        review_findings(fields(), &returned, rows)
            .iter()
            .map(|finding| member_of(finding.field.id)),
    );
    rows.iter()
        .filter(|row| row.changed() && faulty.contains(row.field.as_str()))
        .map(|row| row.field.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::form::format::FindingKind;
    use crate::form::registry::SHORT_DESCRIPTION_MAX;

    #[test]
    fn a_cleared_substitute_survives_a_round_trip_through_storage() {
        let mut state = ReviewState::new();
        state.set(
            "additionalMaterial",
            FieldReview { decision: None, value: Some(Value::Null), note: None },
        );
        let stored = serde_json::to_string(&state).expect("a review state serializes");

        let (read, error) = ReviewState::parse(Some(&stored));

        assert!(error.is_none(), "{error:?}");
        assert_eq!(read.substitute("additionalMaterial"), Some(&Value::Null), "{stored}");
    }

    fn draft(value: serde_json::Value) -> ProjectDraft {
        serde_json::from_value(value).expect("an object deserializes as a draft")
    }

    #[test]
    fn test_diff_marks_only_the_members_that_differ() {
        let published = draft(json!({ "name": "Old", "shortcode": "0801" }));
        let submitted = draft(json!({ "name": "New", "shortcode": "0801" }));

        let rows = diff(Some(&published), &submitted);
        let changed: Vec<&str> = rows.iter().filter(|row| row.changed()).map(|row| row.field.as_str()).collect();
        assert_eq!(changed, ["name"]);
    }

    #[test]
    fn test_diff_keeps_the_submissions_member_order() {
        // The order a reviewer reads is the order the file is written in, so
        // the diff reads like the record rather than like a hash map.
        let submitted = draft(json!({ "name": "N", "shortDescription": "S", "startDate": "2020-01-01" }));
        let rows = diff(None, &submitted);
        let fields: Vec<&str> = rows.iter().map(|row| row.field.as_str()).collect();
        assert_eq!(fields, ["name", "shortDescription", "startDate"]);
    }

    #[test]
    fn test_a_member_the_submission_dropped_is_still_a_row() {
        // A removal is a change a reviewer has to see. Left out of the row set
        // it would be applied without ever being displayed.
        let published = draft(json!({ "name": "N", "provenance": "P" }));
        let submitted = draft(json!({ "name": "N" }));

        let rows = diff(Some(&published), &submitted);
        let dropped = rows
            .iter()
            .find(|row| row.field == "provenance")
            .expect("a row for the dropped member");
        assert!(dropped.changed());
        assert_eq!(dropped.published, Some(json!("P")));
        assert_eq!(dropped.submitted, None);
    }

    #[test]
    fn test_a_member_the_submission_added_is_a_change_against_nothing() {
        let published = draft(json!({ "name": "N" }));
        let submitted = draft(json!({ "name": "N", "provenance": "P" }));

        let rows = diff(Some(&published), &submitted);
        let added = rows
            .iter()
            .find(|row| row.field == "provenance")
            .expect("a row for the added member");
        assert!(added.changed());
        assert_eq!(added.published, None);
    }

    #[test]
    fn test_an_unpublished_project_makes_every_member_a_change() {
        // A local-only project: there is no published side at all, so
        // every member the submission holds is new. The rows are the same shape
        // as any other diff — only the framing around them differs.
        let submitted = draft(json!({ "name": "N", "description": { "en": "D" } }));
        let rows = diff(None, &submitted);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.published.is_none() && row.changed()));
    }

    #[test]
    fn test_a_difference_only_in_whitespace_is_still_a_difference() {
        let published = draft(json!({ "name": "Bernoulli" }));
        let submitted = draft(json!({ "name": "Bernoulli " }));
        assert!(diff(Some(&published), &submitted)[0].changed());
    }

    #[test]
    fn test_review_state_round_trips_through_its_stored_form() {
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview {
                decision: Some(Decision::Accept),
                value: Some(json!("Edited")),
                note: None,
            },
        );
        state.set(
            "provenance",
            FieldReview { decision: Some(Decision::Revert), value: None, note: None },
        );

        let stored = serde_json::to_string(&state).expect("a review state serializes");
        let (read, error) = ReviewState::parse(Some(&stored));
        assert!(error.is_none());
        assert_eq!(read, state);
        assert_eq!(read.decision("name"), Some(Decision::Accept));
        assert_eq!(read.substitute("name"), Some(&json!("Edited")));
        assert_eq!(read.substitute("provenance"), None);
    }

    #[test]
    fn test_an_entry_that_says_nothing_is_not_stored() {
        // "Decided nothing" and "never touched" are the same state, so storing
        // an empty entry would make a reload able to tell them apart when
        // nothing else can.
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );
        state.set("name", FieldReview::default());
        assert!(state.is_empty());
        assert_eq!(serde_json::to_string(&state).expect("serializes"), "{}");
    }

    #[test]
    fn test_an_unreadable_review_state_is_empty_rather_than_an_error() {
        let (state, error) = ReviewState::parse(Some("not json"));
        assert!(state.is_empty());
        assert!(error.is_some());
    }

    #[test]
    fn test_an_unknown_stored_decision_does_not_become_a_known_one() {
        // Silently reading an unknown decision as `Accept` would approve a
        // change on the strength of a value this build does not understand.
        assert_eq!(Decision::parse("approve"), None);
        assert_eq!(Decision::parse(""), None);
        assert_eq!(Decision::parse("accept"), Some(Decision::Accept));
        assert_eq!(Decision::parse("revert"), Some(Decision::Revert));
        assert_eq!(Decision::parse("needs_change"), Some(Decision::NeedsChange));
        for decision in [Decision::Accept, Decision::Revert, Decision::NeedsChange] {
            assert_eq!(Decision::parse(decision.as_str()), Some(decision));
        }
    }

    #[test]
    fn test_accepted_fields_lists_only_the_fields_marked_accept() {
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );
        state.set(
            "abstract",
            FieldReview { decision: Some(Decision::Revert), value: None, note: None },
        );
        state.set(
            "provenance",
            FieldReview {
                decision: None,
                value: Some(json!("a substitute")),
                note: None,
            },
        );
        state.set(
            "shortDescription",
            FieldReview {
                decision: Some(Decision::Accept),
                value: Some(json!("Edited by RDU")),
                note: None,
            },
        );

        assert_eq!(state.accepted_fields(), ["name", "shortDescription"]);
    }

    #[test]
    fn test_a_substitution_is_the_value_stored_on_an_accepted_field() {
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview {
                decision: Some(Decision::Accept),
                value: Some(json!("Edited by RDU")),
                note: None,
            },
        );
        // Accepted as submitted: nothing was put in its place, so there is
        // nothing to show.
        state.set(
            "abstract",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );

        assert_eq!(
            state.get("name").and_then(FieldReview::substitution),
            Some(&json!("Edited by RDU"))
        );
        assert_eq!(state.get("abstract").and_then(FieldReview::substitution), None);
    }

    #[test]
    fn test_a_cleared_field_is_a_real_substitution() {
        // `Some(Value::Null)` is a reviewer clearing a field, a real substitution;
        // filtering it out would hide exactly the case where a value disappeared.
        let mut state = ReviewState::new();
        state.set(
            "endDate",
            FieldReview {
                decision: Some(Decision::Accept),
                value: Some(Value::Null),
                note: None,
            },
        );
        assert_eq!(state.get("endDate").and_then(FieldReview::substitution), Some(&Value::Null));
    }

    #[test]
    fn test_a_reverted_field_reports_neither_a_lock_nor_a_substitution() {
        // A revert discards the submitted value and stores no substitute, so a
        // stored one came from a hand-built body. Reporting it would show the
        // depositor a value RDU explicitly chose not to take.
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview {
                decision: Some(Decision::Revert),
                value: Some(json!("never taken")),
                note: None,
            },
        );
        assert!(state.accepted_fields().is_empty());
        assert!(state.get("name").and_then(FieldReview::substitution).is_none());
    }

    #[test]
    fn test_count_reports_decisions_over_the_fields_asked_about() {
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );
        state.set(
            "abstract",
            FieldReview { decision: Some(Decision::Revert), value: None, note: None },
        );
        // A decision on a field outside the set asked about is not counted:
        // the surface counts the rows it shows.
        state.set(
            "provenance",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );

        let fields = vec!["name".to_string(), "abstract".to_string()];
        assert_eq!(state.count(&fields, Decision::Accept), 1);
        assert_eq!(state.count(&fields, Decision::Revert), 1);
    }

    fn body(pairs: &[(&str, &str)]) -> FormBody {
        FormBody::from_pairs(pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect())
    }

    #[test]
    fn test_no_registry_field_id_begins_with_a_review_prefix() {
        // A field posting under either prefix would be read as a decision or a note.
        for field in registry::FIELDS {
            for prefix in [DECISION_PREFIX, FIELD_NOTE_PREFIX] {
                assert!(
                    !field.id.starts_with(&format!("{prefix}.")),
                    "{} collides with {prefix}",
                    field.id
                );
            }
        }
    }

    #[test]
    fn test_a_stored_state_without_a_note_still_parses() {
        // A stored state need not carry `note`: the field is skipped while empty.
        let (state, error) = ReviewState::parse(Some(r#"{"name":{"decision":"accept","value":"Edited"}}"#));

        assert!(error.is_none(), "{error:?}");
        assert_eq!(state.decision("name"), Some(Decision::Accept));
        assert_eq!(state.note("name"), None);
    }

    #[test]
    fn test_decisions_reads_a_field_note_trimmed_and_an_empty_one_as_none() {
        let published = draft(json!({ "name": "Old", "abstract": "Old" }));
        let submitted = draft(json!({ "name": "New", "abstract": "New" }));
        let rows = diff(Some(&published), &submitted);
        let posted = body(&[
            ("decision.name", "accept"),
            ("field-note.name", "  Spell it as on the grant.  "),
            ("decision.abstract", ""),
            ("field-note.abstract", "   "),
        ]);

        let state = decisions(&posted, &rows, &ReviewState::new(), &submitted, false, true);

        assert_eq!(state.note("name"), Some("Spell it as on the grant."));
        assert_eq!(state.get("abstract"), None);
    }

    #[test]
    fn test_a_body_without_a_changed_rows_decision_key_keeps_its_stored_review() {
        let published = draft(json!({ "name": "Old", "abstract": "Old" }));
        let submitted = draft(json!({ "name": "New", "abstract": "New" }));
        let rows = diff(Some(&published), &submitted);
        let mut stored = ReviewState::new();
        let kept = FieldReview {
            decision: Some(Decision::Accept),
            value: Some(json!("Edited by RDU")),
            note: Some("Spelling fixed.".to_string()),
        };
        stored.set("name", kept.clone());
        stored.set(
            "abstract",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );

        let state = decisions(&body(&[("decision.abstract", "")]), &rows, &stored, &submitted, false, true);

        assert_eq!(state.get("name"), Some(&kept));
        // The key is there and empty: "Not reviewed yet" was chosen, which clears the decision.
        assert_eq!(state.decision("abstract"), None);
    }

    #[test]
    fn test_accept_all_accepts_an_unposted_row_only_while_it_has_no_stored_decision() {
        let published = draft(json!({ "name": "Old", "abstract": "Old" }));
        let submitted = draft(json!({ "name": "New", "abstract": "New" }));
        let rows = diff(Some(&published), &submitted);
        let mut stored = ReviewState::new();
        stored.set(
            "name",
            FieldReview { decision: Some(Decision::Revert), value: None, note: None },
        );

        let state = decisions(&body(&[]), &rows, &stored, &submitted, true, true);

        assert_eq!(state.decision("name"), Some(Decision::Revert));
        assert_eq!(state.decision("abstract"), Some(Decision::Accept));
    }

    #[test]
    fn test_accept_all_leaves_a_needs_change_field_as_it_is() {
        let published = draft(json!({ "name": "Old", "abstract": "Old" }));
        let submitted = draft(json!({ "name": "New", "abstract": "New" }));
        let rows = diff(Some(&published), &submitted);
        let posted = body(&[("decision.name", "needs_change"), ("decision.abstract", "")]);

        let state = decisions(&posted, &rows, &ReviewState::new(), &submitted, true, true);

        assert_eq!(state.decision("name"), Some(Decision::NeedsChange));
        assert_eq!(state.decision("abstract"), Some(Decision::Accept));
    }

    #[test]
    fn test_a_needs_change_field_keeps_its_substitute_and_a_reverted_one_does_not() {
        let published = draft(json!({ "name": "Old", "shortDescription": "Old" }));
        let submitted = draft(json!({ "name": "New", "shortDescription": "New" }));
        let rows = diff(Some(&published), &submitted);
        let posted = body(&[
            ("decision.name", "needs_change"),
            ("name", "Edited by RDU"),
            ("decision.shortDescription", "revert"),
            ("shortDescription", "Edited by RDU"),
        ]);

        let state = decisions(&posted, &rows, &ReviewState::new(), &submitted, false, true);

        assert_eq!(state.substitute("name"), Some(&json!("Edited by RDU")));
        assert_eq!(state.substitute("shortDescription"), None);
    }

    #[test]
    fn test_the_returned_draft_carries_accepted_and_needs_change_substitutes_and_keeps_a_reverted_value() {
        let submitted = draft(json!({
            "name": "Submitted",
            "shortDescription": "Submitted",
            "howToCite": "Submitted",
            "endDate": "2020-12-31",
            "abstract": { "en": "Submitted" },
        }));
        let mut state = ReviewState::new();
        for (field, decision, value) in [
            ("name", Some(Decision::Accept), json!("Edited by RDU")),
            ("shortDescription", Some(Decision::NeedsChange), json!("Edited by RDU")),
            // A revert stores no substitute; this one is hand-built, and still not taken.
            ("howToCite", Some(Decision::Revert), json!("never taken")),
            ("endDate", Some(Decision::Accept), Value::Null),
            // Undecided: request-changes refuses it, so its substitute is never handed back.
            ("abstract", None, json!({ "en": "never taken" })),
        ] {
            let review = FieldReview { decision, value: Some(value), note: None };
            state.set(field, review);
        }

        let handed_back = returned(&submitted, &state);

        assert_eq!(
            serde_json::to_value(&handed_back).unwrap(),
            json!({
                "name": "Edited by RDU",
                "shortDescription": "Edited by RDU",
                "howToCite": "Submitted",
                "abstract": { "en": "Submitted" },
            })
        );
    }

    /// A finished round of `outcome` over `payload` with `state`, as the store reads it back.
    fn a_round(outcome: ReviewOutcome, payload: Option<&str>, state: Option<&str>) -> ReviewRound {
        ReviewRound {
            id: uuid::Uuid::new_v4(),
            shortcode: "0801".to_string(),
            submission_id: uuid::Uuid::new_v4(),
            outcome,
            note: None,
            review_state: state.map(str::to_string),
            submitted_payload: payload.map(str::to_string),
            actor: None,
            at: chrono::Utc::now(),
        }
    }

    const PAYLOAD: &str = r#"{"name":"Submitted","shortDescription":"Submitted"}"#;
    const NAME_ACCEPTED: &str = r#"{"name":{"decision":"accept"}}"#;

    #[test]
    fn test_previous_round_is_none_unless_the_newest_round_asked_for_changes() {
        for outcome in [ReviewOutcome::Approved, ReviewOutcome::Rejected] {
            let rounds = [
                a_round(outcome, Some(PAYLOAD), Some(NAME_ACCEPTED)),
                a_round(ReviewOutcome::ChangesRequested, Some(PAYLOAD), Some(NAME_ACCEPTED)),
            ];
            assert_eq!(previous_round(&rounds).unwrap(), None, "{outcome}");
        }
    }

    #[test]
    fn test_previous_round_looks_past_a_withdrawal() {
        let rounds = [
            a_round(ReviewOutcome::Withdrawn, Some(PAYLOAD), None),
            a_round(ReviewOutcome::ChangesRequested, Some(PAYLOAD), Some(NAME_ACCEPTED)),
        ];
        let previous = previous_round(&rounds).unwrap().expect("the round the withdrawal took back");
        assert_eq!(previous.state.accepted_fields(), ["name"]);
    }

    #[test]
    fn test_only_withdrawals_answer_no_round() {
        let rounds = [a_round(ReviewOutcome::Withdrawn, Some(PAYLOAD), Some(NAME_ACCEPTED))];
        assert_eq!(previous_round(&rounds).unwrap(), None);
    }

    #[test]
    fn test_a_round_that_decided_nothing_returns_its_payload_and_carries_nothing() {
        let rounds = [a_round(ReviewOutcome::ChangesRequested, Some(PAYLOAD), None)];
        let previous = previous_round(&rounds).unwrap().expect("a round that asked for changes");
        let resubmitted = draft(json!({ "name": "Submitted", "shortDescription": "Submitted" }));
        assert!(!previous.changed(&resubmitted, "name"));
        assert!(carried_over(&previous, &resubmitted).is_empty());
    }

    #[test]
    fn test_a_round_without_a_submitted_payload_carries_nothing() {
        let rounds = [a_round(ReviewOutcome::ChangesRequested, None, Some(NAME_ACCEPTED))];
        assert_eq!(previous_round(&rounds).unwrap(), None);
    }

    #[test]
    fn test_an_unparseable_payload_or_state_is_an_error() {
        let bad_payload = [a_round(ReviewOutcome::ChangesRequested, Some("{"), Some(NAME_ACCEPTED))];
        assert!(previous_round(&bad_payload).is_err());
        let bad_state = [a_round(
            ReviewOutcome::ChangesRequested,
            Some(PAYLOAD),
            Some(r#"{"name":1}"#),
        )];
        assert!(previous_round(&bad_state).is_err());
    }

    #[test]
    fn test_carried_over_copies_only_accepts_whose_value_is_the_one_returned() {
        let state = r#"{
            "name": {"decision": "accept", "value": "Edited by RDU", "note": "Shortened"},
            "shortDescription": {"decision": "accept"},
            "howToCite": {"decision": "revert"},
            "keywords": {"decision": "needs_change", "note": "Add one in German"},
            "endDate": {"decision": "accept", "value": null}
        }"#;
        let payload = r#"{
            "name": "Submitted", "shortDescription": "Submitted", "howToCite": "Submitted",
            "keywords": [{"en": "Submitted"}], "endDate": "2020-12-31"
        }"#;
        let rounds = [a_round(ReviewOutcome::ChangesRequested, Some(payload), Some(state))];
        let previous = previous_round(&rounds).unwrap().expect("a round that asked for changes");
        let resubmitted = draft(json!({
            // RDU's substitute, which the returned draft held.
            "name": "Edited by RDU",
            // Changed after the round returned it, so it needs review again.
            "shortDescription": "Rewritten",
            "howToCite": "Submitted",
            "keywords": [{ "en": "Submitted" }],
            // Absent: RDU's clear removed it, and absent compares equal to absent.
        }));

        let carried = carried_over(&previous, &resubmitted);

        assert_eq!(carried.accepted_fields(), ["endDate", "name"]);
        assert_eq!(
            carried.get("name"),
            Some(&FieldReview { decision: Some(Decision::Accept), value: None, note: None }),
            "the decision only, never the substitute or the note"
        );
        assert!(carried.get("howToCite").is_none() && carried.get("keywords").is_none());
    }

    #[test]
    fn test_carried_over_skips_an_accept_a_newer_withdrawal_decided_otherwise() {
        let answered = r#"{
            "name": {"decision": "accept"},
            "shortDescription": {"decision": "accept"},
            "howToCite": {"decision": "accept"},
            "endDate": {"decision": "accept"}
        }"#;
        let payload = r#"{
            "name": "Submitted", "shortDescription": "Submitted", "howToCite": "Submitted", "endDate": "2020-12-31"
        }"#;
        let first_withdrawal = r#"{"name": {"decision": "needs_change", "note": "Not this after all"}}"#;
        let second_withdrawal = r#"{
            "shortDescription": {"decision": "revert"},
            "howToCite": {"decision": "accept"},
            "endDate": {"note": "Check this"}
        }"#;
        let rounds = [
            a_round(ReviewOutcome::Withdrawn, Some(payload), Some(second_withdrawal)),
            a_round(ReviewOutcome::Withdrawn, Some(payload), Some(first_withdrawal)),
            a_round(ReviewOutcome::ChangesRequested, Some(payload), Some(answered)),
        ];
        let previous = previous_round(&rounds).unwrap().expect("the round the withdrawals took back");
        let resubmitted = draft(json!({
            "name": "Submitted", "shortDescription": "Submitted", "howToCite": "Submitted", "endDate": "2020-12-31"
        }));

        assert_eq!(
            carried_over(&previous, &resubmitted).accepted_fields(),
            ["endDate", "howToCite"],
            "a Needs change or a Revert on a withdrawn submission stops the Accept; an Accept or a note does not"
        );
    }

    #[test]
    fn test_an_unparseable_withdrawal_after_the_answered_round_is_an_error() {
        let rounds = [
            a_round(ReviewOutcome::Withdrawn, Some(PAYLOAD), Some(r#"{"name":1}"#)),
            a_round(ReviewOutcome::ChangesRequested, Some(PAYLOAD), Some(NAME_ACCEPTED)),
        ];
        assert!(previous_round(&rounds).is_err());
    }

    #[test]
    fn test_approve_with_a_needs_change_field_is_refused_naming_it_before_any_undecided_one() {
        let published = draft(json!({ "name": "Old", "abstract": "Old" }));
        let submitted = draft(json!({ "name": "New", "abstract": "New" }));
        let rows = diff(Some(&published), &submitted);
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview {
                decision: Some(Decision::NeedsChange),
                value: None,
                note: None,
            },
        );

        let refusal = approval(&submitted, &rows, &state, &[], &Agents::default()).expect_err("refused");

        let ApproveRefusal::NeedsChange { fields } = refusal else {
            panic!("expected NeedsChange, got {refusal:?}");
        };
        assert_eq!(fields, ["name"]);
    }

    /// Two changed fields, `name` and `abstract`, decided as given, with the given field notes; the
    /// submitted draft first.
    fn returning(decided: &[(&str, Decision, Option<&str>)]) -> (ProjectDraft, Vec<FieldDiff>, ReviewState) {
        let published = draft(json!({ "name": "Old", "abstract": "Old" }));
        let submitted = draft(json!({ "name": "New", "abstract": "New" }));
        let mut state = ReviewState::new();
        for (field, decision, note) in decided {
            let review = FieldReview {
                decision: Some(*decision),
                value: None,
                note: note.map(str::to_string),
            };
            state.set(field, review);
        }
        let rows = diff(Some(&published), &submitted);
        (submitted, rows, state)
    }

    #[test]
    fn test_returnable_refuses_an_undecided_field_whatever_the_notes() {
        let (submitted, rows, state) = returning(&[("name", Decision::NeedsChange, Some("Fix it."))]);
        assert_eq!(
            returnable(&submitted, &rows, &state, "A general note."),
            Err(ReturnRefusal::Undecided { count: 1 })
        );
    }

    #[test]
    fn test_returnable_with_no_needs_change_field_requires_the_general_note() {
        let (submitted, rows, state) =
            returning(&[("name", Decision::Accept, None), ("abstract", Decision::Revert, None)]);
        assert_eq!(returnable(&submitted, &rows, &state, "  "), Err(ReturnRefusal::NoteRequired));
        assert_eq!(returnable(&submitted, &rows, &state, "Please extend the abstract."), Ok(()));
    }

    #[test]
    fn test_returnable_refuses_a_needs_change_field_without_a_note_when_there_is_no_general_note() {
        let (submitted, rows, state) = returning(&[
            ("name", Decision::NeedsChange, Some("Spell it as on the grant.")),
            ("abstract", Decision::NeedsChange, None),
        ]);
        assert_eq!(
            returnable(&submitted, &rows, &state, ""),
            Err(ReturnRefusal::FieldNotesRequired { fields: vec!["abstract".to_string()] })
        );
        assert_eq!(returnable(&submitted, &rows, &state, "See the abstract."), Ok(()));
    }

    #[test]
    fn test_returnable_accepts_needs_change_fields_each_with_a_note_and_no_general_note() {
        let (submitted, rows, state) = returning(&[
            ("name", Decision::NeedsChange, Some("Spell it as on the grant.")),
            ("abstract", Decision::Accept, None),
        ]);
        assert!(field_notes_suffice(&rows, &state));
        assert_eq!(returnable(&submitted, &rows, &state, ""), Ok(()));
    }

    /// [`returning`] with `name` accepted as `substitute`, `abstract` reverted.
    fn returning_name_as(substitute: Value) -> (ProjectDraft, Vec<FieldDiff>, ReviewState) {
        let (submitted, rows, mut state) =
            returning(&[("name", Decision::Accept, None), ("abstract", Decision::Revert, None)]);
        state.set(
            "name",
            FieldReview {
                decision: Some(Decision::Accept),
                value: Some(substitute),
                note: None,
            },
        );
        (submitted, rows, state)
    }

    #[test]
    fn test_returnable_refuses_an_accepted_blank_substitute_of_a_required_field() {
        for blank in [Value::Null, json!(""), json!("  ")] {
            let (submitted, rows, state) = returning_name_as(blank.clone());
            assert_eq!(
                returnable(&submitted, &rows, &state, "A general note."),
                Err(ReturnRefusal::AcceptedInvalid { fields: vec!["name".to_string()] }),
                "{blank}"
            );
        }
    }

    #[test]
    fn test_returnable_passes_an_accepted_valid_substitute() {
        let (submitted, rows, state) = returning_name_as(json!("A Corrected Title"));
        assert_eq!(returnable(&submitted, &rows, &state, "A general note."), Ok(()));
    }

    #[test]
    fn test_returnable_refuses_an_accepted_substitute_over_its_fields_cap() {
        let published = draft(json!({ "name": "N", "shortDescription": "Old" }));
        let submitted = draft(json!({ "name": "N", "shortDescription": "New" }));
        let rows = diff(Some(&published), &submitted);
        let mut state = ReviewState::new();
        state.set(
            "shortDescription",
            FieldReview {
                decision: Some(Decision::Accept),
                value: Some(json!("a".repeat(SHORT_DESCRIPTION_MAX + 1))),
                note: None,
            },
        );
        assert_eq!(
            returnable(&submitted, &rows, &state, "A general note."),
            Err(ReturnRefusal::AcceptedInvalid { fields: vec!["shortDescription".to_string()] })
        );
    }

    fn approve(published: Option<&ProjectDraft>, edited: &str) -> Result<(), ApproveRefusal> {
        let submitted = draft(json!({ "shortDescription": edited, "name": "N" }));
        let rows = diff(published, &submitted);
        let mut state = ReviewState::new();
        for row in &rows {
            state.set(
                &row.field,
                FieldReview { decision: Some(Decision::Accept), value: None, note: None },
            );
        }
        approval(&submitted, &rows, &state, &[], &Agents::default())
    }

    #[test]
    fn test_an_rdu_edit_over_the_cap_is_refused_at_approval() {
        let refusal = approve(None, &"a".repeat(SHORT_DESCRIPTION_MAX + 50)).expect_err("over the cap");
        let ApproveRefusal::Format(findings) = refusal else {
            panic!("expected Format, got {refusal:?}");
        };
        assert_eq!(findings[0].control, "shortDescription");
        assert_eq!(findings[0].kind, FindingKind::TooLong { max: SHORT_DESCRIPTION_MAX });
        assert!(!matches!(
            approve(None, &"a".repeat(SHORT_DESCRIPTION_MAX)),
            Err(ApproveRefusal::Format(_))
        ));
    }

    #[test]
    fn test_a_value_the_published_project_holds_over_the_cap_is_not_refused_at_approval() {
        let long = "a".repeat(SHORT_DESCRIPTION_MAX + 50);
        let published = draft(json!({ "shortDescription": long, "name": "Old" }));
        let submitted = draft(json!({ "shortDescription": long, "name": "N" }));
        let rows = diff(Some(&published), &submitted);
        let mut state = ReviewState::new();
        state.set(
            "name",
            FieldReview { decision: Some(Decision::Accept), value: None, note: None },
        );
        let result = approval(&submitted, &rows, &state, &[], &Agents::default());
        assert!(!matches!(result, Err(ApproveRefusal::Format(_))), "{result:?}");

        let edited = approve(Some(&published), &"b".repeat(250));
        assert!(matches!(edited, Err(ApproveRefusal::Format(_))), "{edited:?}");
    }

    const RETURNED_STATE: &str = r#"{
        "accessRights": {"decision": "accept"},
        "name": {"decision": "needs_change", "value": "Edited by RDU", "note": "Use the official name."},
        "shortDescription": {"decision": "revert", "note": "Keep it short."}
    }"#;
    const RETURNED_PAYLOAD: &str = r#"{
        "name": "Submitted",
        "shortDescription": "Submitted",
        "accessRights": {"accessRights": "Open"}
    }"#;

    #[test]
    fn test_a_round_review_gives_each_member_its_decision_note_and_recorded_values() {
        let round = a_round(ReviewOutcome::ChangesRequested, Some(RETURNED_PAYLOAD), Some(RETURNED_STATE));
        let (review, error) = RoundReview::of(&round);
        assert!(error.is_none(), "{error:?}");
        assert!(review.returns_draft());

        let name = review.field("name").expect("name was reviewed");
        assert_eq!(name.decision, Some(Decision::NeedsChange));
        assert_eq!(name.note, Some("Use the official name."));
        assert_eq!(name.substitute, Some(&json!("Edited by RDU")));
        assert_eq!(
            name.recorded,
            Some(RecordedValues {
                submitted: Some(&json!("Submitted")),
                returned: Some(&json!("Edited by RDU"))
            })
        );
        assert_eq!(
            review.field("shortDescription").and_then(|revert| revert.recorded),
            Some(RecordedValues {
                submitted: Some(&json!("Submitted")),
                returned: Some(&json!("Submitted"))
            }),
            "a reverted member is handed back as submitted"
        );
        assert_eq!(review.field("provenance"), None);
        let substituted: Vec<&str> = review.substitutions().map(|(member, _)| member).collect();
        assert_eq!(substituted, ["name"]);
    }

    #[test]
    fn test_an_undecided_fields_value_is_no_substitution() {
        let state = r#"{"name": {"value": "Typed by RDU", "note": "Left undecided."}}"#;
        let round = a_round(ReviewOutcome::ChangesRequested, Some(RETURNED_PAYLOAD), Some(state));
        let (review, _) = RoundReview::of(&round);

        assert_eq!(review.field("name").and_then(|name| name.substitute), None);
        assert_eq!(review.substitutions().count(), 0);
        let returned = review
            .field("name")
            .and_then(|name| name.recorded)
            .and_then(|recorded| recorded.returned);
        assert_eq!(returned, Some(&json!("Submitted")), "the returned draft never applied it");
    }

    #[test]
    fn test_a_dotted_registry_id_reads_its_members_review() {
        let round = a_round(ReviewOutcome::ChangesRequested, Some(RETURNED_PAYLOAD), Some(RETURNED_STATE));
        let (review, _) = RoundReview::of(&round);

        assert!(review.accepts("accessRights.embargoDate"));
        assert!(review.accepts("accessRights.accessRights"));
        assert_eq!(
            review.field("accessRights.embargoDate").and_then(|accepted| accepted.decision),
            Some(Decision::Accept)
        );
        assert!(!review.accepts("name"));
    }

    #[test]
    fn test_changed_compares_the_draft_with_what_the_round_returned() {
        let round = a_round(ReviewOutcome::ChangesRequested, Some(RETURNED_PAYLOAD), Some(RETURNED_STATE));
        let (review, _) = RoundReview::of(&round);
        let mut draft: ProjectDraft = serde_json::from_str(RETURNED_PAYLOAD).unwrap();
        draft.set("name", json!("Edited by RDU"));

        assert!(!review.changed(&draft, "name"), "the draft holds RDU's substitute, as returned");
        draft.set("name", json!("Fixed"));
        assert!(review.changed(&draft, "name"));
        draft.set("accessRights.embargoDate", json!("2030-01-01"));
        assert!(
            review.changed(&draft, "accessRights.accessRights"),
            "a nested edit changes its member"
        );
    }

    #[test]
    fn test_a_round_without_its_payload_gives_decisions_and_notes_only() {
        let round = a_round(ReviewOutcome::ChangesRequested, None, Some(RETURNED_STATE));
        let (review, error) = RoundReview::of(&round);
        assert!(error.is_none(), "{error:?}");
        let mut draft = ProjectDraft::default();
        draft.set("name", json!("Anything"));

        assert!(!review.is_recorded());
        let name = review.field("name").expect("name was reviewed");
        assert_eq!(
            (name.decision, name.note),
            (Some(Decision::NeedsChange), Some("Use the official name."))
        );
        assert_eq!(name.recorded, None);
        assert!(!review.changed(&draft, "name"));
        assert!(review.accepts("accessRights"));
    }

    #[test]
    fn test_only_a_round_that_asked_for_changes_returns_a_draft() {
        for outcome in [
            ReviewOutcome::Approved,
            ReviewOutcome::Rejected,
            ReviewOutcome::Withdrawn,
        ] {
            let (review, _) = RoundReview::of(&a_round(outcome, Some(RETURNED_PAYLOAD), Some(RETURNED_STATE)));
            assert!(!review.returns_draft(), "{outcome}");
        }
    }

    #[test]
    fn test_an_unreadable_payload_reads_as_unrecorded_with_the_error() {
        let round = a_round(ReviewOutcome::ChangesRequested, Some("not json"), Some(RETURNED_STATE));
        let (review, error) = RoundReview::of(&round);

        assert!(error.is_some());
        assert!(!review.is_recorded());
        assert!(review.accepts("accessRights"), "the decisions still read");
    }
}
