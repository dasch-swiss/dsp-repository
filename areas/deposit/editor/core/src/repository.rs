//! The persistence ports, one trait per aggregate.
//!
//! Framework-free: the traits name domain records and [`RepositoryError`], never
//! a `rusqlite` type. Every method is `async` and boxed via `async_trait`
//! rather than a bare `async fn` in a trait: the futures have to be `Send` to be
//! awaited inside an Axum handler, and the traits have to stay dyn-compatible
//! for the `Arc<dyn EditorRepositories>` that `editor-web`'s `EditorState`
//! holds, which is how a test puts a fake behind it and makes a chosen call
//! fail.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::proposals::{EntityProposal, ProposalDecision};
use crate::records::{ApprovedRecord, CreatedProject, DraftRecord, ReviewRound, Submission};

/// A pure edit of a stored draft payload, `None` for no change: what
/// [`EntityProposalRepository::withdraw_rewriting_draft`] applies inside its transaction, so the
/// store never parses a payload.
pub type DraftRewrite = Box<dyn FnOnce(&str) -> Option<String> + Send>;

/// What can go wrong in a repository call.
///
/// [`Self::Backend`] keeps the driver error as a `source` without naming its
/// type, so this crate stays free of a database dependency. Its `Display`
/// includes that source, because every call site logs with `%error`. The
/// driver's message names tables, columns and parameter names, never bound
/// values, so it does not reopen the address-disclosure channel.
#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    /// The row addressed by an update or delete does not exist.
    #[error("{entity} not found")]
    NotFound { entity: &'static str },

    /// A uniqueness constraint rejected the write — a duplicate email, or a
    /// second pending submission for one project.
    #[error("{entity} already exists")]
    Conflict { entity: &'static str },

    /// A stored value the code cannot interpret; see
    /// [`crate::records::UnknownVariant`].
    #[error("stored data could not be read: {0}")]
    Corrupt(String),

    /// Anything the storage backend itself reported.
    #[error("storage backend failed: {0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl RepositoryError {
    /// Wrap a backend error.
    pub fn backend<E: std::error::Error + Send + Sync + 'static>(error: E) -> Self {
        Self::Backend(Box::new(error))
    }
}

/// Shorthand for repository results.
pub type Result<T> = std::result::Result<T, RepositoryError>;

/// Drafts.
#[async_trait]
pub trait DraftRepository: Send + Sync {
    /// Insert or replace the project's draft. Last write wins.
    async fn upsert(&self, draft: &DraftRecord) -> Result<()>;

    async fn find(&self, shortcode: &str) -> Result<Option<DraftRecord>>;

    /// Every draft, newest first — RDU sees all of them, so it can help a
    /// depositor who is stuck before submission.
    async fn list(&self) -> Result<Vec<DraftRecord>>;

    /// `false` if there was no draft to delete.
    async fn delete(&self, shortcode: &str) -> Result<bool>;
}

/// Submissions.
#[async_trait]
pub trait SubmissionRepository: Send + Sync {
    /// Record a project's pending submission. [`RepositoryError::Conflict`] if
    /// one is already pending for that shortcode.
    async fn create(&self, submission: &Submission) -> Result<()>;

    /// Replace state, reviewer, review time and note.
    async fn update(&self, submission: &Submission) -> Result<()>;

    async fn find(&self, id: Uuid) -> Result<Option<Submission>>;

    async fn find_by_shortcode(&self, shortcode: &str) -> Result<Option<Submission>>;

    /// Every submission row, oldest first by submission time, ties broken by shortcode.
    async fn list(&self) -> Result<Vec<Submission>>;

    /// The number of rows whose state `is_pending`, without reading payloads.
    async fn count_pending(&self) -> Result<usize>;

    /// `false` if there was no submission to delete. Covers reject,
    /// depositor discard and the move to approved.
    async fn delete(&self, id: Uuid) -> Result<bool>;
}

#[async_trait]
pub trait ApprovedRecordRepository: Send + Sync {
    async fn create(&self, record: &ApprovedRecord) -> Result<()>;

    /// A project's approved record, as a list that holds at most one: approve
    /// supersedes the earlier record.
    async fn find_by_shortcode(&self, shortcode: &str) -> Result<Vec<ApprovedRecord>>;

    /// Every approved record, oldest approval first.
    ///
    /// What the public endpoint serves, unfiltered, and what the startup comparison
    /// enumerates. That comparison cannot walk the published set instead: a record
    /// whose project the published set no longer holds is invisible to such a walk.
    async fn list_all(&self) -> Result<Vec<ApprovedRecord>>;

    /// `false` if there was no record to delete. Used when the change goes
    /// Online and the local record is discarded.
    async fn delete(&self, id: Uuid) -> Result<bool>;
}

/// Projects RDU created in the editor. Every `shortcode` is the normalized key.
#[async_trait]
pub trait CreatedProjectRepository: Send + Sync {
    /// Register the project and write its seeded draft, in one transaction.
    /// [`RepositoryError::Conflict`] when the shortcode already has a registration or a draft, so
    /// a draft a depositor saved after the caller's checks is never overwritten.
    async fn create(&self, project: &CreatedProject, draft: &DraftRecord) -> Result<()>;

    async fn find(&self, shortcode: &str) -> Result<Option<CreatedProject>>;

    /// Every registration, oldest first.
    async fn list(&self) -> Result<Vec<CreatedProject>>;

    /// The startup sweep's, once the published set carries the shortcode: delete the registration
    /// only, so the draft stays as the published project's draft. `false` if there was none. Not a
    /// removal, which is [`Self::remove`].
    async fn delete_registration(&self, shortcode: &str) -> Result<bool>;

    /// Whether the shortcode holds no submission and no approved record, so [`Self::remove`] would
    /// delete no work waiting on RDU or on a release. The one definition of that rule: `remove`
    /// applies the same check inside its transaction.
    async fn removable(&self, shortcode: &str) -> Result<bool>;

    /// RDU's removal: delete the registration, its draft and its review rounds and withdraw the
    /// project's entity proposals that are live or accepted and unretired, in one transaction,
    /// unless the shortcode has a submission or an approved record.
    /// The check is inside the transaction, so a submission made after the caller's own check
    /// still refuses it.
    async fn remove(&self, shortcode: &str, at: DateTime<Utc>) -> Result<Removal>;
}

/// What [`CreatedProjectRepository::remove`] did. Anything but `Removed` wrote nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Removal {
    Removed,
    /// The project has a submission or an approved record.
    Pending,
    /// No registration under the shortcode.
    NotFound,
}

/// Whether a terminating review action found the submission it named.
///
/// The terminal-state guard as a return value rather than a prior check: a
/// `find` followed by a write has a window, and two reviewers deciding at once
/// is the case this exists for. Every method returning it deletes the
/// submission inside the transaction that records the round, so the delete's
/// row count decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    /// The submission was there. It is gone, and the round is recorded.
    Applied,
    /// Somebody finished it first. **Nothing was written**, including the round.
    AlreadyReviewed,
}

/// The transitions that end a review round and the history they leave.
///
/// Each writing method spans three tables in one transaction: a reject that
/// deleted the submission and then failed to record the round would destroy
/// the depositor's work with nothing saying it existed. The `submissions`
/// delete is also the terminal-state guard, see [`Transition`].
#[async_trait]
pub trait ReviewRoundRepository: Send + Sync {
    /// Approve: delete the submission, insert the approved record it becomes,
    /// record the round. The record's payload is what RDU approved, computed
    /// by the caller, the only layer that knows the form's appliers.
    async fn approve(&self, submission_id: Uuid, record: &ApprovedRecord, round: &ReviewRound) -> Result<Transition>;

    /// Request changes: delete the submission, write the draft it becomes,
    /// record the round. The draft is computed by the caller: the submitted
    /// payload with RDU's substitutions applied ([`crate::review::returned`]); what RDU
    /// decided per field rides on the round.
    async fn request_changes(
        &self,
        submission_id: Uuid,
        draft: &DraftRecord,
        round: &ReviewRound,
    ) -> Result<Transition>;

    /// Reject or withdraw: delete the submission and record the round, leaving
    /// the draft and the published metadata alone. One method because the write
    /// is identical; the outcome and who may ask are the handler's.
    async fn discard(&self, submission_id: Uuid, round: &ReviewRound) -> Result<Transition>;

    /// Every round on one project, **newest first**, so the head of the list is
    /// the one the depositor's form has to show.
    async fn list_for_shortcode(&self, shortcode: &str) -> Result<Vec<ReviewRound>>;
}

/// Entity proposals: a person or organisation a depositor proposes to
/// create, or a change to one their project references.
#[async_trait]
pub trait EntityProposalRepository: Send + Sync {
    /// Insert a proposal for a **new** entity, allocating its `entity_id`
    /// inside the write transaction.
    ///
    /// `published_floor` is the highest id number the published store holds for
    /// that kind, which this layer cannot see. Returns the proposal as stored,
    /// with `entity_id` filled in.
    async fn create_new(&self, proposal: &EntityProposal, published_floor: u32) -> Result<EntityProposal>;

    /// Insert a proposal to change an entity that already exists. `entity_id`
    /// is the caller's; nothing is allocated.
    async fn create_change(&self, proposal: &EntityProposal) -> Result<()>;

    /// Replace a proposal's payload, stamping `updated_at`, while it is `Draft` or `Submitted`:
    /// [`RepositoryError::NotFound`] for any other status, as for an unknown id.
    async fn update_payload(&self, id: Uuid, payload: &str, at: DateTime<Utc>) -> Result<()>;

    /// Record what RDU decided about this proposal, or clear it. Leaves
    /// `status` alone — the status changes only when the round ends.
    async fn set_decision(
        &self,
        id: Uuid,
        decision: Option<ProposalDecision>,
        by: Option<Uuid>,
        at: DateTime<Utc>,
    ) -> Result<()>;

    async fn find(&self, id: Uuid) -> Result<Option<EntityProposal>>;

    /// One project's proposals, oldest first. Every status, so a caller can
    /// filter with `EntityProposal::is_live`.
    async fn list_for_shortcode(&self, shortcode: &str) -> Result<Vec<EntityProposal>>;

    /// Every **live** proposal naming this entity, whatever project it belongs
    /// to.
    async fn list_live_for_entity(&self, entity_id: &str) -> Result<Vec<EntityProposal>>;

    /// Every accepted proposal not yet retired, across all projects.
    ///
    /// Startup-only: the reconciliation pass calls this once per process start
    /// to retire the ones whose entity has since appeared in the published set.
    /// Not indexed for that reason — an index here would cost a write on every
    /// proposal write for a read that runs once per start.
    async fn list_accepted_unretired(&self) -> Result<Vec<EntityProposal>>;

    /// Discard a proposal the depositor abandoned. The row survives as a
    /// tombstone so its allocated id is never handed out again.
    async fn withdraw(&self, id: Uuid, at: DateTime<Utc>) -> Result<()>;

    /// [`Self::withdraw`], and in the same transaction replace the payload of the proposal's
    /// project draft with what `rewrite` returns for it (`None` leaves it), stamped `at` by `by`.
    /// The draft is left alone while a submission short of approved exists, as every other draft
    /// write is, and when there is no draft.
    async fn withdraw_rewriting_draft(
        &self,
        id: Uuid,
        at: DateTime<Utc>,
        by: Option<Uuid>,
        rewrite: DraftRewrite,
    ) -> Result<()>;

    /// Stamp `retired_at` on an accepted `new`-entity proposal whose entity the
    /// startup reconciliation pass has observed in the published set.
    ///
    /// **Refuses a `change` proposal.** Such a proposal names an entity the
    /// published set carries by definition, so membership cannot tell a shipped
    /// edit from an unshipped one, and retiring it drops the edit from the next
    /// approved record's payload for good. The operation is part of this
    /// method's own predicate rather than a check at its one call site, so a
    /// second caller cannot omit it.
    ///
    /// `false` when the row was already retired, when it is a `change`, or when
    /// `id` names no row. A caller counting retirements distinguishes it from
    /// `true`; one merely ensuring the state does not have to.
    async fn retire(&self, id: Uuid, at: DateTime<Utc>) -> Result<bool>;
}

/// The six editor ports at once, so one handle can serve all of them.
///
/// The six traits are the units of dependency: a function that only reads
/// drafts says `&dyn DraftRepository`. This is for a composition root that holds
/// one handle for all of them, since Rust has no trait object over several
/// traits. The blanket impl means neither the SQLite implementation nor a test
/// fake writes `impl EditorRepositories`, and a method is still called through
/// the port that declares it, so nothing here widens what a call site reaches.
pub trait EditorRepositories:
    DraftRepository
    + SubmissionRepository
    + ApprovedRecordRepository
    + ReviewRoundRepository
    + EntityProposalRepository
    + CreatedProjectRepository
{
}

impl<T> EditorRepositories for T where
    T: DraftRepository
        + SubmissionRepository
        + ApprovedRecordRepository
        + ReviewRoundRepository
        + EntityProposalRepository
        + CreatedProjectRepository
{
}
