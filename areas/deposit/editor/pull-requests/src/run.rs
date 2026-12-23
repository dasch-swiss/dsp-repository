//! The per-record loop: the skip rule, the force-push guard, and the job summary.
//!
//! Pull-request state is derived from GitHub and keyed on the project's
//! shortcode, never on the record id. A record id identifies a row the editor
//! may legitimately replace, while the conflict being avoided is per project
//! file, so keying on the record would let a superseded record's pull request
//! go unseen and a second one open against the same file.
//!
//! The one exception: a merged pull request speaks only for the record its
//! body names (`pull_requests_for`).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use editor_core::agents::Agents;
use editor_core::approved_records_api::{ApprovedRecordView, ProposedEntityView};
use editor_core::canonical::{write_entity, write_project};
use editor_core::form::registry::GIT_OWNED;
use editor_core::proposals::{entity_id_number, ProposalKind, ProposalOperation};
use serde_json::Value;
use shared_metadata::project::{is_valid_shortcode, ProjectRaw};

use crate::config::Config;
use crate::editor::Editor;
use crate::enrichment::{self, ENRICHMENT_FILE};
use crate::forge::{
    branch_for, record_line, renumbered_line, EditorPullRequest, Forge, PullRequestState, OPENED_BY_TRAILER,
};
use crate::manifest::{self, MANIFEST_FILE};
use crate::{layout, renumber};

/// What one run did, for the operator reading the job log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub considered: usize,
    pub opened: usize,
    pub updated: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// What happened to one record.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// A new pull request.
    Opened {
        url: String,
    },
    /// Force-pushed onto a pull request that was already open.
    Updated {
        url: String,
    },
    /// Not acted on, for `reason`; `url` is the pull request that speaks for
    /// the record, when there is one.
    Skipped {
        url: Option<String>,
        reason: &'static str,
    },
    Failed {
        reason: String,
    },
}

const MERGED_REASON: &str = "a pull request for this record is already merged";
const ON_MAIN_REASON: &str = "main already carries this record";

/// The job summary's title and table header. A table needs the blank line
/// before it, or the title and the header row fuse into one paragraph.
const SUMMARY_HEADER: &str =
    "## Editor pull requests\n\n| Project | Record | Outcome | Pull request | Reason |\n| --- | --- | --- | --- | --- |\n";

/// Written in place of the table when the editor holds no approved record.
const SUMMARY_NO_RECORDS: &str = "## Editor pull requests\n\nThe editor holds no approved records.\n";

pub fn open_pull_requests(config: &Config, editor: &Editor, forge: &dyn Forge) -> Result<Summary, String> {
    let records = editor.approved_records()?;
    handle_records(config, &records, forge)
}

/// Each record's row is appended to the job summary as soon as that record is
/// handled, so a run that aborts on a later listing error keeps the rows it
/// already wrote. A summary that cannot be written never stops the loop: the
/// first write failure is returned only after every record has been handled.
fn handle_records(config: &Config, records: &[ApprovedRecordView], forge: &dyn Forge) -> Result<Summary, String> {
    let mut summary = Summary::default();
    let summary_path = config.step_summary.as_deref();
    let mut write_failure: Option<String> = None;
    let mut write = |text: &str| {
        if let Some(path) = summary_path {
            if let Err(error) = append_to_summary(path, text) {
                eprintln!("{error}");
                write_failure.get_or_insert(error);
            }
        }
    };

    write(if records.is_empty() {
        SUMMARY_NO_RECORDS
    } else {
        SUMMARY_HEADER
    });
    let mut pull_requests = forge.editor_pull_requests()?;

    for record in records {
        let outcome =
            handle_record(config, forge, record, &pull_requests).unwrap_or_else(|reason| Outcome::Failed { reason });
        finish(record, &outcome, &mut summary);
        write(&summary_row(record, &outcome));

        // Re-derived after each record, not read once per run: the pull request
        // this record just opened claims entity ids the next record must not
        // allocate again, and another run may have opened one meanwhile.
        pull_requests = forge.editor_pull_requests()?;
    }
    match write_failure {
        Some(error) => Err(error),
        None => Ok(summary),
    }
}

fn handle_record(
    config: &Config,
    forge: &dyn Forge,
    record: &ApprovedRecordView,
    pull_requests: &[EditorPullRequest],
) -> Result<Outcome, String> {
    // The shortcode arrives over the wire and becomes both a git ref and a
    // path under the data directory, so it is checked before either is built.
    if !is_valid_shortcode(&record.shortcode) {
        return Ok(Outcome::Failed {
            reason: format!("{:?} is not a usable shortcode", record.shortcode),
        });
    }

    let branch = branch_for(&record.shortcode);
    let on_branch = pull_requests_for(pull_requests, record);

    // Merged for this record: the change has landed, and reconciliation
    // discards the record when a release carries it.
    if let Some(merged) = on_branch
        .iter()
        .find(|pull_request| pull_request.state == PullRequestState::Merged)
    {
        return Ok(Outcome::Skipped { url: Some(merged.url.clone()), reason: MERGED_REASON });
    }

    let Some(project) = record.project.as_ref() else {
        return Ok(Outcome::Failed {
            reason: record
                .problem
                .clone()
                .unwrap_or_else(|| "the record carries no publishable project".to_string()),
        });
    };

    // Before anything is written: a reviewer's fixups on this branch must not be
    // silently overwritten by the next trigger.
    if let Some(message) = forge.remote_tip_message(&branch)? {
        if !message.contains(OPENED_BY_TRAILER) {
            return Ok(Outcome::Failed {
                reason: format!(
                    "{branch} has a tip commit this run did not make; refusing to force-push over it. \
                     Merge its pull request, or close it and delete the branch, then run again."
                ),
            });
        }
    }

    // Every entity is checked before any is written. A record failing halfway
    // would otherwise leave an untracked file behind — `git checkout -B` does
    // not remove one — and the next record's manifest would count it.
    if let Err(reason) = check_entities(&record.entities) {
        return Ok(Outcome::Failed { reason });
    }

    forge.start_branch(&branch, &config.data_dir)?;

    let taken = taken_ids(&config.data_dir, pull_requests, &branch)?;
    let landed = landed_entities(pull_requests, &branch);
    let fresh: Vec<ProposedEntityView> = record
        .entities
        .iter()
        .filter(|entity| landed.landed_id(entity).is_none())
        .cloned()
        .collect();
    let mapping = renumber::plan(&fresh, &taken);
    let mut references = mapping.clone();
    for entity in &record.entities {
        if let Some(id) = landed.landed_id(entity).filter(|id| *id != entity.id) {
            references.insert(entity.id.clone(), id);
        }
    }
    let mut written = Vec::new();

    for entity in &fresh {
        let id = mapping.get(&entity.id).unwrap_or(&entity.id).clone();
        let mut body = entity.body.clone();
        renumber::rewrite(&mut body, &references);
        let Value::Object(members) = &mut body else {
            unreachable!("check_entities rejected every non-object body")
        };
        // The filename stem must equal the stored id, so the renumbered id is
        // written into the body rather than left as the editor sent it.
        members.insert("id".to_string(), Value::String(id.clone()));

        let path = layout::entity_path(&config.data_dir, &entity.kind, &id);
        let rendered = write_entity(&body).map_err(|error| format!("could not write {id}: {error}"))?;
        write_file(&path, &rendered)?;
        written.push(path);
    }

    let mut value =
        serde_json::to_value(project).map_err(|error| format!("could not read the published project: {error}"))?;
    renumber::rewrite(&mut value, &references);
    let project: ProjectRaw = serde_json::from_value(value)
        .map_err(|error| format!("renumbering produced an unreadable project: {error}"))?;

    // The record's shortcode is the editor's folded key; a new file is named with the project's own
    // spelling, as the committed files are. Equal up to case, so it is as safe in a path.
    let stem = if project.shortcode.eq_ignore_ascii_case(&record.shortcode) {
        &project.shortcode
    } else {
        &record.shortcode
    };
    let path = layout::project_path(&config.data_dir, stem, &project.name);
    let project = if path.exists() {
        with_git_owned(project, &path)?
    } else {
        project
    };
    let rendered = write_project(&project).map_err(|error| format!("could not write {}: {error}", record.shortcode))?;
    write_file(&path, &rendered)?;
    written.push(path);

    let rows = enrichment::add_skeleton_rows(&config.data_dir, &project)?;
    if !rows.is_empty() {
        written.push(config.data_dir.join(ENRICHMENT_FILE));
    }
    manifest::rewrite(&config.data_dir)?;
    written.push(config.data_dir.join(MANIFEST_FILE));

    let open = on_branch
        .iter()
        .find(|pull_request| pull_request.state == PullRequestState::Open);

    // Nothing differs from the base branch: an earlier pull request landed this
    // very content. Pushing would open an empty pull request or rewrite an open
    // one to an empty change.
    if !forge.commit(&written, &commit_message(record, &mapping, &rows))? {
        return Ok(match open {
            Some(open) => Outcome::Failed {
                reason: format!(
                    "{ON_MAIN_REASON}, so the open pull request {} carries a superseded record; close it",
                    open.url
                ),
            },
            None => Outcome::Skipped { url: None, reason: ON_MAIN_REASON },
        });
    }
    forge.force_push(&branch)?;
    let body = pull_request_body(record, &mapping, &rows);

    // An open pull request is updated, not joined by a second that no record would reference.
    // Its body is edited after the push, never before: a body naming a record the branch does
    // not carry would, once merged, skip that record unpublished.
    if let Some(open) = open {
        forge.edit_pull_request_body(&open.url, &body).map_err(|error| {
            format!("pushed onto {}, but its body still names the earlier record: {error}", open.url)
        })?;
        return Ok(Outcome::Updated { url: open.url.clone() });
    }

    let title = subject(record);
    let url = forge.open_pull_request(&branch, &title, &body)?;
    Ok(Outcome::Opened { url })
}

/// `project` with the members git owns taken from the published file at `path`, so a record whose
/// copies predate RDU's edits in the repository never writes them back.
fn with_git_owned(project: ProjectRaw, path: &Path) -> Result<ProjectRaw, String> {
    let published: Value = std::fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
        .map_err(|error| format!("could not read the published file {}: {error}", path.display()))?;
    let mut value =
        serde_json::to_value(project).map_err(|error| format!("could not read the published project: {error}"))?;
    for member in GIT_OWNED {
        if let Some(owned) = published.get(member) {
            value[member] = owned.clone();
        }
    }
    serde_json::from_value(value).map_err(|error| {
        format!(
            "the published file {} holds a git-owned member the project cannot carry: {error}",
            path.display()
        )
    })
}

/// Whether every entity in a record can be written, checked in one pass.
///
/// `kind` and `id` both become a path under the data directory, so both are
/// held to the id grammar before one is built: `entity_id_number` accepts only
/// `{kind}-{number}`, which can neither traverse nor be absolute.
fn check_entities(entities: &[ProposedEntityView]) -> Result<(), String> {
    for entity in entities {
        let Ok(kind) = entity.kind.parse::<ProposalKind>() else {
            return Err(format!("{:?} is not an entity kind", entity.kind));
        };
        if entity_id_number(kind, &entity.id).is_none() {
            return Err(format!("{:?} is not a usable {kind} id", entity.id));
        }
        if !entity.body.is_object() {
            return Err(format!("the body of {} is not a JSON object", entity.id));
        }
    }
    Ok(())
}

/// Every entity id a proposed one may not collide with: the published set, plus
/// the ids held by sibling pull requests that are still open.
///
/// A published entity file that will not load is an error, not an empty slot.
/// [`Agents`] reports such a file and carries on without it, which would leave
/// its id looking free and let an allocation overwrite a committed entity.
fn taken_ids(
    data_dir: &Path,
    pull_requests: &[EditorPullRequest],
    own_branch: &str,
) -> Result<BTreeSet<String>, String> {
    let (published, errors) = Agents::load_from(&data_dir.join("persons"), &data_dir.join("organizations"));
    if !errors.is_empty() {
        let reported: Vec<String> = errors.iter().map(ToString::to_string).collect();
        return Err(format!(
            "the published entity set did not load cleanly, so a proposed id cannot be checked against it: {}",
            reported.join("; ")
        ));
    }
    let mut taken: BTreeSet<String> = published.all().map(|agent| agent.id.clone()).collect();

    for pull_request in pull_requests {
        // This record's own branch is about to be force-pushed over, so the ids
        // it holds are this record's to reuse. A merged pull request's files are
        // already in the published set above.
        if pull_request.head_ref == own_branch || pull_request.state != PullRequestState::Open {
            continue;
        }
        taken.extend(pull_request.files.iter().filter_map(|path| entity_id_at(path)));
    }
    Ok(taken)
}

/// The entities that already landed on main through merged pull requests from
/// `own_branch`, whichever record each one named.
///
/// A `new` proposal stays on its record until a release carries it, so a re-approved project
/// still carries an entity that landed: writing it again would duplicate it. A renumbered entity
/// landed under a different id than the record says, and only the [`renumbered_line`] in the
/// pull request's body links the two.
#[derive(Default)]
struct Landed {
    ids: BTreeSet<String>,
    renumbered: BTreeMap<String, String>,
}

impl Landed {
    /// The id `entity` landed under, when it is a `new` proposal that landed,
    /// either directly or as the original of a renumbering. A `change` proposal
    /// never counts.
    fn landed_id(&self, entity: &ProposedEntityView) -> Option<String> {
        if !matches!(entity.operation.parse(), Ok(ProposalOperation::New)) {
            return None;
        }
        if let Some(landed) = self.renumbered.get(&entity.id) {
            return Some(landed.clone());
        }
        // A renumbering's target landed as another proposal's entity, so a proposal that
        // carries that id itself is a different entity and still needs writing.
        let renumbered_onto = self.renumbered.values().any(|landed| landed == &entity.id);
        (self.ids.contains(&entity.id) && !renumbered_onto).then(|| entity.id.clone())
    }
}

fn landed_entities(pull_requests: &[EditorPullRequest], own_branch: &str) -> Landed {
    let mut merged: Vec<&EditorPullRequest> = pull_requests
        .iter()
        .filter(|pull_request| pull_request.head_ref == own_branch && pull_request.state == PullRequestState::Merged)
        .collect();
    // Oldest first, so the newest pull request's mapping wins a clash.
    merged.sort_by_key(|pull_request| pull_request.number);

    let mut landed = Landed::default();
    for pull_request in merged {
        let files: BTreeSet<String> = pull_request.files.iter().filter_map(|path| entity_id_at(path)).collect();
        // A body line is editable text, so a renumbering counts only when its target is a file
        // this pull request carried, of the same kind as the id it replaces.
        let renumbered = pull_request
            .renumbered
            .iter()
            .filter(|(from, to)| files.contains(*to) && kind_of(from).is_some() && kind_of(from) == kind_of(to));
        landed
            .renumbered
            .extend(renumbered.map(|(from, to)| (from.clone(), to.clone())));
        landed.ids.extend(files);
    }
    landed
}

/// The kind of a well-formed entity id, `person-417` being a person.
fn kind_of(id: &str) -> Option<ProposalKind> {
    let (kind, _) = id.rsplit_once('-')?;
    let kind = kind.parse::<ProposalKind>().ok()?;
    entity_id_number(kind, id).map(|_| kind)
}

/// The entity id a changed path claims, or `None` for a path that is not an
/// entity file.
fn entity_id_at(path: &str) -> Option<String> {
    let (directory, file) = path.rsplit_once('/')?;
    if !directory.ends_with("persons") && !directory.ends_with("organizations") {
        return None;
    }
    Some(file.strip_suffix(".json")?.to_string())
}

/// The pull requests on this record's branch that speak for it: all except a
/// merged one naming another record. The skip rule starts here.
fn pull_requests_for<'a>(
    pull_requests: &'a [EditorPullRequest],
    record: &ApprovedRecordView,
) -> Vec<&'a EditorPullRequest> {
    let branch = branch_for(&record.shortcode);
    let id = record.id.to_string();
    pull_requests
        .iter()
        .filter(|pull_request| pull_request.head_ref == branch)
        .filter(|pull_request| {
            pull_request.state != PullRequestState::Merged || pull_request.record.as_deref() == Some(id.as_str())
        })
        .collect()
}

/// Counts the outcome, and names a failure in the job log.
///
/// Never stops the run: the remaining records still deserve their own attempt.
fn finish(record: &ApprovedRecordView, outcome: &Outcome, summary: &mut Summary) {
    summary.considered += 1;
    match outcome {
        Outcome::Opened { .. } => summary.opened += 1,
        Outcome::Updated { .. } => summary.updated += 1,
        Outcome::Skipped { .. } => summary.skipped += 1,
        Outcome::Failed { reason } => {
            summary.failed += 1;
            eprintln!("{}: {reason}", record.shortcode);
        }
    }
}

/// One job-summary table row. The shortcode and the reason are free text and go through [`cell`];
/// the pull request URL stays plain so GitHub links it.
fn summary_row(record: &ApprovedRecordView, outcome: &Outcome) -> String {
    let (word, url, reason) = match outcome {
        Outcome::Opened { url } => ("opened", url.as_str(), ""),
        Outcome::Updated { url } => ("updated", url.as_str(), ""),
        Outcome::Skipped { url, reason } => ("skipped", url.as_deref().unwrap_or(""), *reason),
        Outcome::Failed { reason } => ("failed", "", reason.as_str()),
    };
    format!(
        "| {} | {} | {word} | {} | {} |\n",
        cell(&record.shortcode),
        record.id,
        url,
        cell(reason)
    )
}

/// Free text made safe to sit in one table cell. GitHub renders the job summary
/// as Markdown with HTML, so a link or tag in the text would render live; inside
/// a code span it is shown as text. A pipe is escaped as `\|` because a table
/// row splits on it even inside a code span. Empty text stays an empty cell.
fn cell(value: &str) -> String {
    let text = one_line(value);
    if text.is_empty() {
        return text;
    }
    format!("`{}`", text.replace('|', "\\|"))
}

fn append_to_summary(path: &Path, text: &str) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|error| format!("could not write the job summary {}: {error}", path.display()))
}

fn subject(record: &ApprovedRecordView) -> String {
    format!("feat(dpe-data): publish the approved metadata for {}", record.shortcode)
}

/// The commit message, carrying the trailer the force-push guard reads back.
fn commit_message(record: &ApprovedRecordView, mapping: &BTreeMap<String, String>, rows: &[String]) -> String {
    let mut message = format!("{}\n\n{}\n", subject(record), notes(mapping, rows));
    message.push_str(&format!("\n{OPENED_BY_TRAILER}\n"));
    message
}

fn pull_request_body(record: &ApprovedRecordView, mapping: &BTreeMap<String, String>, rows: &[String]) -> String {
    format!(
        "Approved in the metadata editor on {}.\n\n{}\n\n{}\n",
        record.approved_at.strftime("%Y-%m-%d"),
        notes(mapping, rows),
        record_line(&record.id.to_string())
    )
}

/// What a reviewer needs to know beyond the diff: which ids moved, and which
/// temporal-coverage values still need a range.
///
/// Each renumbering is a [`renumbered_line`], parsed back by `forge::renumbered_in`.
fn notes(mapping: &BTreeMap<String, String>, rows: &[String]) -> String {
    let mut lines = Vec::new();
    if !mapping.is_empty() {
        lines.push("These entity ids were already taken and were renumbered:".to_string());
        for (from, to) in mapping {
            lines.push(renumbered_line(from, to));
        }
    }
    for name in rows {
        lines.push(format!(
            "`{}` has no date range yet and was added to {ENRICHMENT_FILE} as unresolved; replace it with a W3CDTF range if it is a period.",
            one_line(name)
        ));
    }
    if lines.is_empty() {
        lines.push("No entity ids were renumbered and every temporal coverage value already resolves.".to_string());
    }
    lines.join("\n")
}

/// A depositor's free text, made safe to sit in a commit message, a pull
/// request body and a job-summary table cell. It is interpolated inside a code
/// span, so a backtick would break out of it and a newline would end the line
/// (or the table row) — and GitHub links an `@name` or a `#123` that escapes
/// one.
fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character == '`' || character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, contents).map_err(|error| format!("could not write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use jiff::Timestamp;
    use uuid::Uuid;

    use super::*;
    use crate::forge::{record_in, renumbered_in};

    const CREATED_URL: &str = "https://github.com/dasch-swiss/dsp-repository/pull/999";
    const EXISTING_URL: &str = "https://github.com/dasch-swiss/dsp-repository/pull/412";

    /// A forge that answers from fixed state and records what it was asked to
    /// do, so a test can assert that a skip wrote nothing.
    #[derive(Default)]
    struct FakeForge {
        pull_requests: Vec<EditorPullRequest>,
        tip_message: Option<String>,
        /// Makes `commit` report that nothing differed from the base branch.
        nothing_to_commit: bool,
        calls: RefCell<Vec<String>>,
        bodies: RefCell<Vec<String>>,
    }

    impl FakeForge {
        fn did(&self, what: &str) -> bool {
            self.calls.borrow().iter().any(|call| call == what)
        }
    }

    impl Forge for FakeForge {
        fn editor_pull_requests(&self) -> Result<Vec<EditorPullRequest>, String> {
            Ok(self.pull_requests.clone())
        }

        fn remote_tip_message(&self, _branch: &str) -> Result<Option<String>, String> {
            Ok(self.tip_message.clone())
        }

        fn start_branch(&self, _branch: &str, _data_dir: &Path) -> Result<(), String> {
            self.calls.borrow_mut().push("start".to_string());
            Ok(())
        }

        fn commit(&self, _paths: &[PathBuf], _message: &str) -> Result<bool, String> {
            self.calls.borrow_mut().push("commit".to_string());
            Ok(!self.nothing_to_commit)
        }

        fn force_push(&self, _branch: &str) -> Result<(), String> {
            self.calls.borrow_mut().push("push".to_string());
            Ok(())
        }

        fn open_pull_request(&self, _branch: &str, _title: &str, body: &str) -> Result<String, String> {
            self.calls.borrow_mut().push("create".to_string());
            self.bodies.borrow_mut().push(body.to_string());
            Ok(CREATED_URL.to_string())
        }

        fn edit_pull_request_body(&self, _url: &str, body: &str) -> Result<(), String> {
            self.calls.borrow_mut().push("edit".to_string());
            self.bodies.borrow_mut().push(body.to_string());
            Ok(())
        }
    }

    fn pull_request(branch: &str, state: PullRequestState, url: &str) -> EditorPullRequest {
        EditorPullRequest {
            number: 412,
            url: url.to_string(),
            head_ref: branch.to_string(),
            state,
            files: Vec::new(),
            record: None,
            renumbered: BTreeMap::new(),
        }
    }

    fn naming(mut pull_request: EditorPullRequest, record: &ApprovedRecordView) -> EditorPullRequest {
        pull_request.record = Some(record.id.to_string());
        pull_request
    }

    /// A data directory holding one real committed project, so the publish path
    /// writes a project the canonical writer accepts rather than a stub.
    fn fixture(name: &str) -> Config {
        let dir = std::env::temp_dir().join(format!("editor-pull-requests-run-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["projects", "persons", "organizations"] {
            std::fs::create_dir_all(dir.join(sub)).expect("a fixture directory");
        }
        Config {
            editor_base_url: "https://editor.example".to_string(),
            repository: "dasch-swiss/dsp-repository".to_string(),
            step_summary: None,
            data_dir: dir,
        }
    }

    fn committed_project() -> ProjectRaw {
        let path = editor_core::checkout_dpe_data_dir().join("projects/0803_incunabula.json");
        let json = std::fs::read_to_string(path).expect("a committed project should be readable");
        serde_json::from_str(&json).expect("a committed project should parse")
    }

    fn record(shortcode: &str, project: Option<ProjectRaw>, problem: Option<String>) -> ApprovedRecordView {
        ApprovedRecordView {
            id: Uuid::new_v4(),
            shortcode: shortcode.to_string(),
            approved_at: Timestamp::now(),
            project,
            entities: Vec::new(),
            problem,
        }
    }

    #[test]
    fn the_pull_request_body_names_the_approvals_utc_date() {
        let record = ApprovedRecordView {
            approved_at: "2026-09-08T01:30:00+02:00".parse().unwrap(),
            ..record("0803", None, None)
        };
        let body = pull_request_body(&record, &BTreeMap::new(), &[]);
        assert!(body.starts_with("Approved in the metadata editor on 2026-09-07.\n"), "{body}");
    }

    #[test]
    fn a_merged_pull_request_skips_the_record_and_nothing_is_written() {
        let config = fixture("merged");
        let record = record("0803", Some(committed_project()), None);
        let forge = FakeForge {
            pull_requests: vec![naming(
                pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL),
                &record,
            )],
            ..FakeForge::default()
        };

        let outcome = handle_record(&config, &forge, &record, &forge.pull_requests)
            .expect("the skip rule decides without failing");

        assert_eq!(
            outcome,
            Outcome::Skipped { url: Some(EXISTING_URL.to_string()), reason: MERGED_REASON }
        );
        assert!(!forge.did("start") && !forge.did("commit") && !forge.did("push"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn nothing_to_commit_and_no_open_pull_request_skips_without_pushing_or_opening_one() {
        let config = fixture("nothing-to-commit");
        let record = record("0803", Some(committed_project()), None);
        let forge = FakeForge { nothing_to_commit: true, ..FakeForge::default() };

        let outcome = handle_record(&config, &forge, &record, &forge.pull_requests).expect("the record is decided");

        assert_eq!(outcome, Outcome::Skipped { url: None, reason: ON_MAIN_REASON });
        assert!(!forge.did("push") && !forge.did("create") && !forge.did("edit"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn nothing_to_commit_with_an_open_pull_request_fails_naming_it_and_pushes_nothing() {
        let config = fixture("nothing-to-commit-open");
        let record = record("0803", Some(committed_project()), None);
        let forge = FakeForge {
            pull_requests: vec![pull_request("editor/0803", PullRequestState::Open, EXISTING_URL)],
            nothing_to_commit: true,
            ..FakeForge::default()
        };

        let outcome = handle_record(&config, &forge, &record, &forge.pull_requests).expect("the record is decided");

        let Outcome::Failed { reason } = outcome else {
            panic!("expected a failure, got {outcome:?}");
        };
        assert!(reason.contains(EXISTING_URL), "{reason}");
        assert!(!forge.did("push") && !forge.did("create") && !forge.did("edit"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_merged_pull_request_naming_an_earlier_record_does_not_skip_a_newer_one() {
        let config = fixture("merged-earlier");
        let earlier = record("0803", Some(committed_project()), None);
        let newer = record("0803", Some(committed_project()), None);
        let forge = FakeForge {
            pull_requests: vec![naming(
                pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL),
                &earlier,
            )],
            ..FakeForge::default()
        };

        let outcome = handle_record(&config, &forge, &newer, &forge.pull_requests).expect("the newer record is opened");

        assert_eq!(outcome, Outcome::Opened { url: CREATED_URL.to_string() });
        assert!(forge.did("push") && forge.did("create"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn an_open_pull_request_is_force_pushed_onto_and_renamed_and_no_second_one_is_opened() {
        let config = fixture("open");
        let earlier = record("0803", Some(committed_project()), None);
        let newer = record("0803", Some(committed_project()), None);
        let forge = FakeForge {
            pull_requests: vec![naming(
                pull_request("editor/0803", PullRequestState::Open, EXISTING_URL),
                &earlier,
            )],
            ..FakeForge::default()
        };

        let outcome =
            handle_record(&config, &forge, &newer, &forge.pull_requests).expect("an open pull request is updated");

        assert_eq!(outcome, Outcome::Updated { url: EXISTING_URL.to_string() });
        assert!(forge.did("push"), "the branch is force-pushed");
        assert!(!forge.did("create"), "a second pull request must not be opened");
        let bodies = forge.bodies.borrow();
        assert_eq!(bodies.len(), 1, "the open pull request's body is edited once");
        assert_eq!(record_in(&bodies[0]), Some(newer.id.to_string()));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn no_pull_request_force_pushes_and_opens_a_new_one() {
        let config = fixture("none");
        let forge = FakeForge::default();

        let record = record("0803", Some(committed_project()), None);

        let outcome = handle_record(&config, &forge, &record, &[]).expect("a new pull request is opened");

        assert_eq!(outcome, Outcome::Opened { url: CREATED_URL.to_string() });
        assert!(forge.did("push") && forge.did("create"));
        assert_eq!(record_in(&forge.bodies.borrow()[0]), Some(record.id.to_string()));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// Reopening a closed pull request is never correct: somebody deliberately
    /// ended that review, so the retry is a new one.
    #[test]
    fn a_closed_unmerged_pull_request_gets_a_new_one_rather_than_being_reopened() {
        let config = fixture("closed");
        let forge = FakeForge {
            pull_requests: vec![pull_request("editor/0803", PullRequestState::Closed, EXISTING_URL)],
            ..FakeForge::default()
        };

        let outcome = handle_record(
            &config,
            &forge,
            &record("0803", Some(committed_project()), None),
            &forge.pull_requests,
        )
        .expect("a closed pull request is retried");

        assert_eq!(outcome, Outcome::Opened { url: CREATED_URL.to_string() });
        assert!(forge.did("create"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_branch_tip_the_pull_request_run_did_not_make_is_refused_before_anything_is_written() {
        let config = fixture("guard");
        let forge = FakeForge {
            tip_message: Some("fix(dpe-data): correct the contact address\n".to_string()),
            ..FakeForge::default()
        };

        let outcome = handle_record(&config, &forge, &record("0803", Some(committed_project()), None), &[])
            .expect("the guard reports rather than erroring");

        let Outcome::Failed { reason } = outcome else {
            panic!("expected a refusal, got {outcome:?}")
        };
        assert!(reason.contains("editor/0803"), "{reason}");
        assert!(!forge.did("start") && !forge.did("push"), "nothing may be written or pushed");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_tip_this_run_made_is_force_pushed_over() {
        let config = fixture("own-tip");
        let forge = FakeForge {
            tip_message: Some(format!("feat(dpe-data): publish 0803\n\n{OPENED_BY_TRAILER}\n")),
            ..FakeForge::default()
        };

        handle_record(&config, &forge, &record("0803", Some(committed_project()), None), &[])
            .expect("its own tip is replaceable");

        assert!(forge.did("push"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// The editor still serves a record whose draft could not be converted, carrying its error.
    #[test]
    fn a_record_with_no_publishable_project_fails() {
        let config = fixture("problem");
        let forge = FakeForge::default();
        let record = record("0803", None, Some("shortDescription is required".to_string()));

        let outcome = handle_record(&config, &forge, &record, &[]).expect("a problem is returned as a failure");

        assert_eq!(outcome, Outcome::Failed { reason: "shortDescription is required".to_string() });
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn every_commit_carries_the_trailer_the_guard_reads() {
        let message = commit_message(&record("0803", None, None), &BTreeMap::new(), &[]);
        assert!(message.contains(OPENED_BY_TRAILER), "{message}");
        assert!(
            message.starts_with("feat(dpe-data): publish the approved metadata for 0803\n"),
            "{message}"
        );
    }

    #[test]
    fn each_outcome_renders_its_word_url_and_reason() {
        let record = record("0803", None, None);
        let id = record.id;

        let opened = summary_row(&record, &Outcome::Opened { url: CREATED_URL.to_string() });
        assert_eq!(opened, format!("| `0803` | {id} | opened | {CREATED_URL} |  |\n"));

        let updated = summary_row(&record, &Outcome::Updated { url: EXISTING_URL.to_string() });
        assert_eq!(updated, format!("| `0803` | {id} | updated | {EXISTING_URL} |  |\n"));

        let skipped = summary_row(
            &record,
            &Outcome::Skipped { url: Some(EXISTING_URL.to_string()), reason: MERGED_REASON },
        );
        assert_eq!(
            skipped,
            format!(
                "| `0803` | {id} | skipped | {EXISTING_URL} | `a pull request for this record is already merged` |\n"
            )
        );

        let on_main = summary_row(&record, &Outcome::Skipped { url: None, reason: ON_MAIN_REASON });
        assert_eq!(
            on_main,
            format!("| `0803` | {id} | skipped |  | `main already carries this record` |\n")
        );

        let failed = summary_row(&record, &Outcome::Failed { reason: "no usable project".to_string() });
        assert_eq!(failed, format!("| `0803` | {id} | failed |  | `no usable project` |\n"));
    }

    #[test]
    fn a_depositors_text_cannot_reshape_the_row_or_render_live() {
        let piped = record("08|3\n", None, None);
        let id = piped.id;
        let row = summary_row(&piped, &Outcome::Failed { reason: "bad `a|b`\nsecond line".to_string() });
        assert_eq!(row, format!("| `08\\|3` | {id} | failed |  | `bad  a\\|b  second line` |\n"));
        assert_eq!(row.matches('\n').count(), 1, "one row is one line: {row:?}");

        let linked = record("[x](https://evil.example)", None, None);
        let id = linked.id;
        let row = summary_row(&linked, &Outcome::Failed { reason: "<img src=x>|".to_string() });
        assert_eq!(
            row,
            format!("| `[x](https://evil.example)` | {id} | failed |  | `<img src=x>\\|` |\n")
        );
    }

    fn config_writing_summary_to(name: &str, path: &Path) -> Config {
        Config { step_summary: Some(path.to_path_buf()), ..fixture(name) }
    }

    #[test]
    fn the_summary_holds_the_header_then_one_row_per_record_in_order() {
        let path = std::env::temp_dir().join(format!("editor-pull-requests-summary-rows-{}.md", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let config = config_writing_summary_to("summary-rows", &path);
        let forge = FakeForge::default();
        let records = [
            record("0803", Some(committed_project()), None),
            record("0804", None, Some("shortDescription is required".to_string())),
        ];

        let summary = handle_records(&config, &records, &forge).expect("both records are handled");

        assert_eq!((summary.opened, summary.failed), (1, 1));
        let written = std::fs::read_to_string(&path).expect("the summary file exists");
        let rows = written.strip_prefix(SUMMARY_HEADER).expect("the header comes first");
        let rows: Vec<&str> = rows.lines().collect();
        assert_eq!(rows.len(), 2, "{written}");
        assert!(rows[0].contains("`0803`") && rows[0].contains("| opened |") && rows[0].contains(CREATED_URL));
        assert!(
            rows[1].contains("`0804`")
                && rows[1].contains("| failed |")
                && rows[1].contains("`shortDescription is required`")
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn no_records_writes_the_no_records_line_and_no_table() {
        let path = std::env::temp_dir().join(format!("editor-pull-requests-summary-empty-{}.md", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let config = config_writing_summary_to("summary-empty", &path);

        handle_records(&config, &[], &FakeForge::default()).expect("nothing to handle");

        let written = std::fs::read_to_string(&path).expect("the summary file exists");
        assert_eq!(written, SUMMARY_NO_RECORDS);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn an_unwritable_summary_does_not_stop_the_records_but_fails_the_run() {
        let path = std::env::temp_dir()
            .join(format!("editor-pull-requests-no-such-dir-{}", std::process::id()))
            .join("summary.md");
        let config = config_writing_summary_to("summary-unwritable", &path);
        let forge = FakeForge::default();
        let records = [
            record("0803", Some(committed_project()), None),
            record("0803", Some(committed_project()), None),
        ];

        let result = handle_records(&config, &records, &forge);

        let error = result.expect_err("a summary that cannot be written fails the run");
        assert!(error.contains("job summary"), "{error}");
        let created = forge.calls.borrow().iter().filter(|call| *call == "create").count();
        assert_eq!(created, 2, "every record is still attempted");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_sibling_open_pull_requests_entity_ids_are_taken() {
        let config = fixture("siblings");
        let pull_requests = vec![EditorPullRequest {
            number: 1,
            url: EXISTING_URL.to_string(),
            head_ref: "editor/0804".to_string(),
            state: PullRequestState::Open,
            files: vec![
                format!("{}/persons/person-417.json", editor_core::DPE_DATA_DIR),
                format!("{}/projects/0804_x.json", editor_core::DPE_DATA_DIR),
            ],
            record: None,
            renumbered: BTreeMap::new(),
        }];

        let taken = taken_ids(&config.data_dir, &pull_requests, "editor/0803").expect("the fixture loads");

        assert!(taken.contains("person-417"), "a sibling's proposed id is taken");
        assert!(!taken.contains("0804_x"), "a project file is not an entity id");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn the_records_own_branch_does_not_make_its_ids_taken() {
        let config = fixture("own-ids");
        let pull_requests = vec![EditorPullRequest {
            number: 1,
            url: EXISTING_URL.to_string(),
            head_ref: "editor/0803".to_string(),
            state: PullRequestState::Open,
            files: vec![format!("{}/persons/person-417.json", editor_core::DPE_DATA_DIR)],
            record: None,
            renumbered: BTreeMap::new(),
        }];

        let taken = taken_ids(&config.data_dir, &pull_requests, "editor/0803").expect("the fixture loads");

        assert!(!taken.contains("person-417"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn an_entity_kind_or_id_that_would_escape_the_data_directory_is_refused() {
        let config = fixture("traversal");
        let forge = FakeForge::default();

        let escapes = [
            ("person", "/tmp/pull-requests-should-never-write-here"),
            ("person", "../../../etc/shadow"),
            ("../../../etc", "person-001"),
            ("person", "person-001/../../../x"),
            ("person", "organization-001"),
        ];
        for (kind, id) in escapes {
            let mut record = record("0803", Some(committed_project()), None);
            record.entities = vec![ProposedEntityView {
                kind: kind.to_string(),
                operation: "new".to_string(),
                id: id.to_string(),
                body: serde_json::json!({ "givenNames": ["Ada"] }),
            }];

            let outcome = handle_record(&config, &forge, &record, &[]).expect("a bad entity is returned as a failure");

            assert!(
                matches!(outcome, Outcome::Failed { .. }),
                "{kind:?}/{id:?} produced {outcome:?}"
            );
        }
        assert!(!forge.did("push"), "nothing may be pushed");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// The second entity is an ordinary malformed proposal: `ProposedEntityView::from_proposal`
    /// gives an unparseable payload a null body.
    #[test]
    fn a_record_that_fails_on_a_later_entity_writes_none_of_them() {
        let config = fixture("all-or-nothing");
        let forge = FakeForge::default();

        let mut record = record("0803", Some(committed_project()), None);
        record.entities = vec![
            ProposedEntityView {
                kind: "person".to_string(),
                operation: "new".to_string(),
                id: "person-001".to_string(),
                body: serde_json::json!({"givenNames": ["Ada"], "familyNames": ["Lovelace"]}),
            },
            ProposedEntityView {
                kind: "person".to_string(),
                operation: "new".to_string(),
                id: "person-002".to_string(),
                body: Value::Null,
            },
        ];

        let outcome = handle_record(&config, &forge, &record, &[]).expect("a bad body is returned as a failure");

        assert!(matches!(outcome, Outcome::Failed { .. }), "{outcome:?}");
        assert!(
            !config.data_dir.join("persons/person-001.json").exists(),
            "the first entity must not survive the second's rejection"
        );
        assert!(!forge.did("start"), "the branch is not even started");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_shortcode_that_is_not_a_shortcode_is_refused_before_a_ref_is_built() {
        let config = fixture("bad-shortcode");
        let forge = FakeForge::default();

        for candidate in ["../../etc", "0803/../0804", "", "has space"] {
            let outcome = handle_record(&config, &forge, &record(candidate, Some(committed_project()), None), &[])
                .expect("a bad shortcode is returned as a failure");
            assert!(matches!(outcome, Outcome::Failed { .. }), "{candidate:?} produced {outcome:?}");
        }
        assert!(!forge.did("start") && !forge.did("push"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn an_unloadable_published_entity_set_stops_the_record_rather_than_risking_an_overwrite() {
        let config = fixture("bad-corpus");
        std::fs::write(config.data_dir.join("persons/person-001.json"), "{ not json")
            .expect("a broken published person");

        let error =
            taken_ids(&config.data_dir, &[], "editor/0803").expect_err("a corpus that does not load is refused");

        assert!(error.contains("person-001"), "{error}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// A `new` entity colliding with the published set is renumbered, and the
    /// project's reference to it moves with it.
    #[test]
    fn a_colliding_entity_is_renumbered_and_the_project_reference_follows() {
        let config = fixture("renumber");
        std::fs::write(
            config.data_dir.join("persons/person-001.json"),
            r#"{"id": "person-001", "givenNames": ["Taken"], "familyNames": ["Already"], "jobTitles": []}"#,
        )
        .expect("a published person");

        let mut record = record("0803", Some(committed_project()), None);
        record.entities = vec![ProposedEntityView {
            kind: "person".to_string(),
            operation: "new".to_string(),
            id: "person-001".to_string(),
            body: serde_json::json!({"id": "person-001", "givenNames": ["Ada"], "familyNames": ["Lovelace"]}),
        }];
        if let Some(project) = record.project.as_mut() {
            project.contact_point = Some(vec!["person-001".to_string()]);
        }

        let forge = FakeForge::default();
        handle_record(&config, &forge, &record, &[]).expect("the record publishes");

        let renumbered = std::fs::read_to_string(config.data_dir.join("persons/person-002.json"))
            .expect("the proposed person is written under the next free id");
        assert!(renumbered.contains("Lovelace"), "{renumbered}");
        assert!(
            renumbered.contains("\"id\": \"person-002\""),
            "the body carries the new id: {renumbered}"
        );

        let published = std::fs::read_to_string(config.data_dir.join("persons/person-001.json"))
            .expect("the published person is readable");
        assert!(published.contains("Already"), "the published person must not be overwritten");

        // The fixture starts with no committed project for 0803, so the file
        // is the new-project path `layout` derived from the shortcode and name.
        let written_project = std::fs::read_dir(config.data_dir.join("projects"))
            .expect("the projects directory is readable")
            .flatten()
            .map(|entry| entry.path())
            .next()
            .expect("the project is written");
        let project = std::fs::read_to_string(&written_project).expect("the project is readable");
        assert!(
            project.contains("person-002"),
            "the reference follows the renumbering: {project}"
        );
        assert!(!project.contains("person-001"), "no reference is left pointing at the taken id");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    const PUBLISHED_PERSON: &str =
        r#"{"id": "ID", "givenNames": ["Published"], "familyNames": ["Already"], "jobTitles": []}"#;

    fn publish_person(config: &Config, id: &str) {
        std::fs::write(
            config.data_dir.join(format!("persons/{id}.json")),
            PUBLISHED_PERSON.replace("ID", id),
        )
        .expect("a published person");
    }

    fn new_person_referenced_by_the_project(id: &str) -> ApprovedRecordView {
        let mut record = record("0803", Some(committed_project()), None);
        record.entities = vec![ProposedEntityView {
            kind: "person".to_string(),
            operation: "new".to_string(),
            id: id.to_string(),
            body: serde_json::json!({"id": id, "givenNames": ["Ada"], "familyNames": ["Lovelace"]}),
        }];
        if let Some(project) = record.project.as_mut() {
            project.contact_point = Some(vec![id.to_string()]);
        }
        record
    }

    fn only_written_project(config: &Config) -> String {
        let path = std::fs::read_dir(config.data_dir.join("projects"))
            .expect("the projects directory is readable")
            .flatten()
            .map(|entry| entry.path())
            .next()
            .expect("the project is written");
        std::fs::read_to_string(path).expect("the project is readable")
    }

    /// A `new` proposal stays on its record until a release carries it, so a
    /// re-approval after the first pull request merged still holds it.
    #[test]
    fn an_entity_that_landed_through_a_merged_pull_request_is_neither_renumbered_nor_written() {
        let config = fixture("landed");
        publish_person(&config, "person-417");
        let earlier = record("0803", Some(committed_project()), None);
        let mut landed = naming(pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL), &earlier);
        landed.files = vec![format!("{}/persons/person-417.json", editor_core::DPE_DATA_DIR)];
        let forge = FakeForge { pull_requests: vec![landed], ..FakeForge::default() };
        let record = new_person_referenced_by_the_project("person-417");

        let outcome =
            handle_record(&config, &forge, &record, &forge.pull_requests).expect("the re-approved record publishes");

        assert_eq!(outcome, Outcome::Opened { url: CREATED_URL.to_string() });
        let published = std::fs::read_to_string(config.data_dir.join("persons/person-417.json")).expect("still there");
        assert!(
            published.contains("Published") && !published.contains("Lovelace"),
            "{published}"
        );
        assert!(!config.data_dir.join("persons/person-418.json").exists(), "no duplicate entity");
        assert!(!forge.bodies.borrow()[0].contains("Renumbered"), "{}", forge.bodies.borrow()[0]);
        let project = only_written_project(&config);
        assert!(project.contains("person-417"), "{project}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// The landed file is `person-418`, while the record still says
    /// `person-417`: only the pull request body's line connects the two.
    #[test]
    fn an_entity_that_landed_renumbered_is_found_through_the_body_line_and_referenced_by_its_landed_id() {
        let config = fixture("landed-renumbered");
        publish_person(&config, "person-417");
        publish_person(&config, "person-418");
        let earlier = record("0803", Some(committed_project()), None);
        let mut landed = naming(pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL), &earlier);
        landed.files = vec![format!("{}/persons/person-418.json", editor_core::DPE_DATA_DIR)];
        landed.renumbered = renumbered_in(&renumbered_line("person-417", "person-418"));
        let forge = FakeForge { pull_requests: vec![landed], ..FakeForge::default() };
        let record = new_person_referenced_by_the_project("person-417");

        handle_record(&config, &forge, &record, &forge.pull_requests).expect("the re-approved record publishes");

        let published = std::fs::read_to_string(config.data_dir.join("persons/person-418.json")).expect("still there");
        assert!(
            published.contains("Published") && !published.contains("Lovelace"),
            "{published}"
        );
        assert!(!config.data_dir.join("persons/person-419.json").exists(), "no duplicate entity");
        let project = only_written_project(&config);
        assert!(project.contains("person-418") && !project.contains("person-417"), "{project}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn the_pull_request_body_carries_its_renumbering_in_a_form_the_pull_request_run_reads_back() {
        let record = record("0803", Some(committed_project()), None);
        let mapping = BTreeMap::from([("person-417".to_string(), "person-418".to_string())]);

        assert_eq!(renumbered_in(&pull_request_body(&record, &mapping, &[])), mapping);
    }

    #[test]
    fn a_renumbering_whose_target_the_pull_request_did_not_carry_is_ignored() {
        let earlier = record("0803", Some(committed_project()), None);
        let mut merged = naming(pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL), &earlier);
        merged.files = vec![format!("{}/persons/person-418.json", editor_core::DPE_DATA_DIR)];
        merged.renumbered = BTreeMap::from([
            ("person-417".to_string(), "person-001".to_string()),
            ("person-500".to_string(), "organization-418".to_string()),
        ]);

        let landed = landed_entities(&[merged], "editor/0803");

        assert!(landed.renumbered.is_empty(), "{:?}", landed.renumbered);
    }

    /// `person-418` landed as the renumbered `person-417`, so a proposal that is
    /// itself `person-418` is a different person and must still be written.
    #[test]
    fn a_proposal_carrying_a_renumberings_target_id_is_not_mistaken_for_the_landed_entity() {
        let config = fixture("landed-renumbered-target");
        publish_person(&config, "person-417");
        publish_person(&config, "person-418");
        let earlier = record("0803", Some(committed_project()), None);
        let mut landed = naming(pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL), &earlier);
        landed.files = vec![format!("{}/persons/person-418.json", editor_core::DPE_DATA_DIR)];
        landed.renumbered = renumbered_in(&renumbered_line("person-417", "person-418"));
        let forge = FakeForge { pull_requests: vec![landed], ..FakeForge::default() };
        let record = new_person_referenced_by_the_project("person-418");

        handle_record(&config, &forge, &record, &forge.pull_requests).expect("the re-approved record publishes");

        let written = std::fs::read_to_string(config.data_dir.join("persons/person-419.json"))
            .expect("the new person is written under the next free id");
        assert!(written.contains("Lovelace"), "{written}");
        let project = only_written_project(&config);
        assert!(project.contains("person-419"), "{project}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// An open pull request has not landed anything: only a merged one counts.
    #[test]
    fn an_entity_in_an_open_pull_request_on_the_records_branch_has_not_landed() {
        let config = fixture("open-not-landed");
        let mut open = pull_request("editor/0803", PullRequestState::Open, EXISTING_URL);
        open.files = vec![format!("{}/persons/person-417.json", editor_core::DPE_DATA_DIR)];
        let forge = FakeForge { pull_requests: vec![open], ..FakeForge::default() };
        let record = new_person_referenced_by_the_project("person-417");

        handle_record(&config, &forge, &record, &forge.pull_requests).expect("the record publishes");

        let written =
            std::fs::read_to_string(config.data_dir.join("persons/person-417.json")).expect("the entity is written");
        assert!(written.contains("Lovelace"), "{written}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    /// A `change` proposal rewrites a published entity, so an id in a merged
    /// pull request's files does not make it landed.
    #[test]
    fn a_change_to_an_entity_a_merged_pull_request_carried_is_still_written() {
        let config = fixture("change-not-landed");
        publish_person(&config, "person-417");
        let earlier = record("0803", Some(committed_project()), None);
        let mut merged = naming(pull_request("editor/0803", PullRequestState::Merged, EXISTING_URL), &earlier);
        merged.files = vec![format!("{}/persons/person-417.json", editor_core::DPE_DATA_DIR)];
        let forge = FakeForge { pull_requests: vec![merged], ..FakeForge::default() };
        let mut record = new_person_referenced_by_the_project("person-417");
        record.entities[0].operation = "change".to_string();

        handle_record(&config, &forge, &record, &forge.pull_requests).expect("the record publishes");

        let written =
            std::fs::read_to_string(config.data_dir.join("persons/person-417.json")).expect("the entity is written");
        assert!(written.contains("Lovelace"), "{written}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_created_projects_approved_record_is_collected_as_a_new_canonical_file_and_counted() {
        // A project created in the editor, once its depositor filled it in: the members creation
        // derived, the rest from a committed project so it converts.
        let config = fixture("created");
        let mut draft = editor_core::draft::ProjectDraft::from_raw(&committed_project());
        let seed = editor_core::creation::seed("08AB", "Basler Fotoarchiv");
        for member in seed.fields() {
            draft.set(member, seed.get(member).cloned().expect("a seeded member"));
        }
        let approved = editor_core::records::ApprovedRecord {
            id: Uuid::new_v4(),
            shortcode: "08ab".to_string(),
            payload: serde_json::to_string(&draft).expect("a draft serializes"),
            approved_by: None,
            approved_at: Timestamp::now(),
        };
        let record = ApprovedRecordView::from_record(&approved, &[]);
        let project = record.project.clone().expect("a filled-in created project converts");
        let forge = FakeForge::default();

        let outcome = handle_record(&config, &forge, &record, &[]).expect("the record is handled");

        assert_eq!(outcome, Outcome::Opened { url: CREATED_URL.to_string() });
        let path = config.data_dir.join("projects/08AB_basler-fotoarchiv.json");
        let written = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{} is written", path.display()));
        assert_eq!(written, write_project(&project).expect("renders"), "canonical form");
        assert!(
            written.contains(r#""pid": "https://ark.dasch.swiss/ark:/72163/1/08AB""#),
            "{written}"
        );
        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(config.data_dir.join(MANIFEST_FILE)).expect("the manifest is written"),
        )
        .expect("the manifest parses");
        assert_eq!(manifest["projects"], 1, "{manifest}");
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }

    #[test]
    fn a_published_projects_git_owned_members_are_taken_from_its_file() {
        // RDU added the licence and completed the citation in the repository; the record holds the
        // copies from before, and a later submission must not write them back.
        let config = fixture("git-owned");
        let published = committed_project();
        assert!(!published.legal_info.is_empty(), "the fixture must carry a licence");
        std::fs::write(
            config.data_dir.join("projects/0803_incunabula.json"),
            write_project(&published).expect("renders"),
        )
        .expect("the published file is written");
        let mut stale = published.clone();
        stale.legal_info = Vec::new();
        stale.how_to_cite = "A seeded citation.".to_string();
        stale.name = "Incunabula, edited".to_string();

        handle_record(&config, &FakeForge::default(), &record("0803", Some(stale.clone()), None), &[])
            .expect("the record is handled");

        let written = std::fs::read_to_string(config.data_dir.join("projects/0803_incunabula.json"))
            .expect("the file is rewritten in place");
        let mut expected = stale;
        expected.legal_info = published.legal_info;
        expected.how_to_cite = published.how_to_cite;
        assert_eq!(written, write_project(&expected).expect("renders"));
        let _ = std::fs::remove_dir_all(&config.data_dir);
    }
}
