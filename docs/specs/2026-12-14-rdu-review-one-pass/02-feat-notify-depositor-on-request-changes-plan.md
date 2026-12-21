---
title: "feat(editor,identity): mail the project's depositors when RDU requests changes"
type: feat
date: 2026-12-17
author: "Marcin Procyk"
status: reviewed
repository: dsp-repository
linear: DEV-8516
linear_project: rdu-reviews-a-submission-in-one-pass-and-the-depositor-fixes-it-in-one-5afbfaa957a0
---

# feat(editor,identity): mail the project's depositors when RDU requests changes

## Overview

When RDU finishes a review round with "Request changes", the editor mails every depositor assigned to the project: which fields to fix with RDU's note for each, the general note, and a link to the project. Today nothing is sent, and a depositor finds out only by opening the editor (DEV-8516, stage project 1111).

Mail belongs to the identity capability (`areas/deposit/docs/adr/0004-two-capabilities-identity-and-editor.md`), so the editor reaches it through a new port in `editor-ports`, implemented in `identity-store`. This is roadmap Phase 7 of the Linear project "RDU reviews a submission in one pass, and the depositor fixes it in one round" (P-DEV-434). It reads the review round model of `01-feat-review-round-model-plan.md`: the "Needs change" decision and the per-field note (that plan's Phase 3).

All paths are under `areas/deposit/` unless they start at the repository root. Code references are to `feature/dev-8512-review-round-model` at `badd6174`, by function name.

## Problem Statement / Motivation

RDU's "Request changes" hands the project back as a draft, and the only signal is inside the editor: the round box on the depositor's form. In the stage test the only mail from `noreply@dasch.swiss` was the sign-in code. A depositor who does not open the editor never learns that RDU is waiting on them. The editor has no way to send mail: the `Mailer` trait is in `identity-core` and its transports are in `identity-store`, and no editor crate may depend on either (ADR-0004, `ARCH-MAP.md` Editor boundary rules).

## Proposed Solution

Decisions taken with the owner in planning, each with the reason it holds:

1. **A port that mails a project, not an address.** `editor-ports` declares `DepositorMail::mail_depositors(&ProjectMail)`, where `ProjectMail` is a shortcode, a subject and a plain-text body. `identity-store` implements it as `LiveDepositorMail`: it looks up the recipients, sends through identity's `Mailer` and records each delivery. The editor writes the words (field labels, notes and the Needs change state are its vocabulary), and identity owns the addresses, which never cross the boundary: the editor holds no email address today and still holds none afterwards.
2. **Recipients are the project's Depositors.** Every **Depositor** (identity's `CONTEXT.md`) with the project as an **Assigned project**: `groups.has(Group::Depositor)` and a `user_shortcodes` row matching the project's shortcode ASCII case-insensitively, `Actor::may_reach`'s depositor half. An account only in `staff` or `rdu` is never mailed, whatever its `user_shortcodes` rows: it reaches the project through no assignment (`rdu` reaches every project, `staff` alone reaches none). An account in both `rdu` and `depositor` and assigned the project is mailed, because it is that project's depositor. The submitter is not added separately: a submitter whose assignment was removed no longer has access, and a removed account's assignments are deleted with it. With nobody assigned, nothing is sent and the reviewer is told.
3. **Sent after the round commits, inline for the reviewer; never rolled back.** `finish` (`editor/web/src/handlers/review.rs`) calls the port in the `Transition::Applied` arm of a request-changes, after the store's transaction has committed, before `refresh_menu` and before rendering the finished page. `LiveDepositorMail` runs its send loop in a spawned task and awaits it, so a request the browser abandons mid-send (a double click on the confirm button, a navigation) does not cut the loop short: every recipient is still tried and the outcome still logged. A request abandoned in the short window between the commit and the port call sends nothing; the reviewer sees the project left the queue and tells the depositor, as for any failed send. A failed or partial send leaves the round as written, logs the classification (never an address), and the finished page tells the reviewer to contact the depositors themselves. No retry, no outbox. The login code already awaits its send inside the request, with the same SMTP command timeout (lettre's default, 60 s).
4. **A delivery is recorded in `mail_sends`, and no cap is checked before it.** Each message the transport accepts is one `MailSendRepository::record` row for the recipient, so the global cap keeps counting everything this deployment sends through the shared relay. A notification is not refused by a cap: it is triggered by a signed-in RDU member finishing a round, not by an anonymous form, and a cap refusal would silently drop the depositor's only notice. A notification does count toward that depositor's daily login-code cap (20 by default); a project sees a few rounds, not twenty a day.
5. **A link when the editor knows its own origin.** A new optional service setting, `EDITOR_PUBLIC_URL`: this deployment's origin, without a trailing slash (the stage origin on stage). The mail links `<public url>/projects/<shortcode>`; a signed-out depositor lands on `/login?next=/projects/<shortcode>` and returns there after signing in (`deposit_shell::safe_next` admits the path). Unset (dev, PR previews), the mail names the project and tells the depositor to sign in to the editor, without a link. Startup refuses a value that does not start with `http://` or `https://`. It is a different setting from the pull-request run's `EDITOR_BASE_URL` repository variable, which is always the production origin.
6. **"Request changes" only.** Approve and reject send no mail, as today; they are added when someone asks. DEV-8516 reports only the request-changes gap.

The mail, plain text like the login code:

```text
Subject: RDU asked for changes to <name> (<shortcode>)

RDU has reviewed <name> (<shortcode>) and asked for changes before it can be published. The project is a draft again, and you can edit it.

Please fix these fields:
- <Label>: <note>
- <Label>

RDU's note:
<general note>

Open the project, make the changes and submit it again:
<public url>/projects/<shortcode>

You receive this because you are a depositor of this project.
```

The field list holds the changed fields whose decision is Needs change, in the review page's row order, each with its note when it has one; it is left out when there is none. "RDU's note" is left out when the general note is empty (allowed once every Needs change field has its own note). Without a project name the subject and the first line use the shortcode alone. Without `EDITOR_PUBLIC_URL` the link paragraph reads "Sign in to the DaSCH Metadata Editor, make the changes and submit it again." The shortcode in the subject, the link and `ProjectMail.shortcode` is the submission's normalized key (`context.submission.shortcode`), never the path segment as the reviewer typed it.

Out of scope:

- **Approve and reject mails** (decision 6).
- **Proposed people and organisations.** Request-changes moves them back to Draft with no notes (Planning A, Out of scope); the mail lists fields only, as the round box does.
- **A record of who was notified.** The round does not store the send's outcome; the log line and `mail_sends` are the trace.
- **Retrying a failed send.** The reviewer is told on the finished page.

## Alternative Approaches Considered

- **A port that lists a project's addresses, and one that sends to an address.** More general, but email addresses would enter `editor-web`, which today holds none, and the editor would decide recipients over identity's data. Rejected.
- **Identity writes the mail** (`changes_requested(shortcode, fields, notes)`). Identity would have to know review vocabulary: field labels, Needs change, the round box wording. Rejected: wrong owner.
- **Send in a background task and render at once.** The reviewer never waits, but never learns that the mail failed either. Rejected; the task is spawned only so an abandoned request cannot cut the loop short, and the handler still awaits it.
- **Spawning the commit and the send together from the handler**, which would also close the window between commit and port call. `editor-web` has no `tokio` dependency outside its tests, and the window is one log line long once the call precedes `refresh_menu`. Rejected.
- **An `Info` alert when nobody is assigned**, the tile's tone for a normal state. The reviewer has to act (assign a depositor, or tell one), which is the tile's rule for `Warning`. Rejected.
- **An outbox table and a sweep that retries.** Guaranteed delivery, at the cost of a migration in `editor.sqlite` and a worker, for a failure the reviewer can cover by telling the depositor. Rejected for now.
- **Checking the daily caps before a notification**, or a `kind` column on `mail_sends` so notifications leave the per-account cap alone. The caps bound what an anonymous `POST /login` can make the relay send; a notification is not that. A `kind` column is a migration for a count no one is close to. Rejected.
- **`EDITOR_PUBLIC_URL` required under `EDITOR_ENV=PROD`.** Guarantees the link, but the deploy that ships this would refuse to start until ops-deploy sets it. Rejected for an after-ship setting, with a startup log line when it is unset.
- **Reusing the name `EDITOR_BASE_URL`.** It already names the pull-request run's repository variable, documented as never stage's origin; the service setting holds the stage origin on stage. Rejected: one name, two opposite stage rules.
- **The link from the request's `Host` header.** No setting, but a mail's content would follow a client-supplied header. Rejected.
- **Constructing the mailer in `deposit-server` instead of in `Identity::start`.** It would make the root construct every adapter, as ADR-0004's shape describes, but moves the SMTP settings out of `IdentitySettings` and changes `Identity::start`'s signature and its startup order. Instead `Identity` exposes the mailer it built (`Identity::mailer`), and `deposit-server` passes it to `LiveDepositorMail::new` without naming its type, so the root still names no `core` crate.
- **A new `UserRepository` query for the accounts holding a shortcode.** `LiveUserDirectory` already reads `UserRepository::list` and filters it, with one query; the account table is small. Rejected until it is not.
- **A flag on `MailReport` saying the console transport took the mail**, so a dev or preview server does not tell the reviewer an email was sent. The login code has the same property, and stage and production always run a relay. Rejected; `operations.md` says what the console transport counts.

## Technical Considerations

- **The port's shape.** `editor-ports` is `std` only and has no `async_trait`: the port returns a `PortFuture`, its types are `String`s and counts, and a failed recipient lookup is `Unavailable`. Illustrative:

  ```rust
  // editor/ports/src/lib.rs (illustrative)
  /// A plain-text message for every depositor assigned to a project. Identity resolves
  /// the addresses; they never reach the editor.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ProjectMail {
      pub shortcode: String,
      pub subject: String,
      pub body: String,
  }

  /// What one [`DepositorMail::mail_depositors`] call reached. Both zero: nobody is assigned.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct MailReport {
      pub delivered: usize,
      pub failed: usize,
  }

  pub trait DepositorMail: Send + Sync {
      /// A failed delivery is counted. `Err` means the outcome is unknown: the recipients
      /// could not be read, or the send loop ended without a report (some mails may have gone).
      fn mail_depositors<'a>(&'a self, mail: &'a ProjectMail) -> PortFuture<'a, Result<MailReport, Unavailable>>;
  }
  ```

- **`LiveDepositorMail`** (`identity/store/src/live.rs`) holds the `IdentityRepositories` bundle and the `Arc<dyn Mailer>`, like the other `Live*` adapters, so a test can put `FaultyStore` in front. It reads `UserRepository::list` the way `LiveUserDirectory::display_names` does (`map_err(Unavailable::new)`), keeps the recipients of decision 2 through one private predicate whose doc comment names its twin, `Actor::may_reach`'s depositor half, and sends to each in turn inside one `tokio::spawn`ed task (`identity-store` already depends on `tokio`), awaiting its `JoinHandle`. The task is `'static`: it owns clones of both `Arc`s, the recipients and the `ProjectMail`, and runs `.in_current_span()` (`tracing::Instrument`) so its events keep the request's trace and span fields. A `MailError::Unreachable` stops the loop and counts every recipient left as failed (the relay is down for all of them); `Refused` and `Malformed` (an address stored as entered that is no mailbox) count one failure and go on. A delivery's `record` failure is logged and swallowed, as `record_send` does for a login code. A `JoinError` (the task panicked or the runtime is shutting down) is logged at `error` and answers `Unavailable`. A shutdown mid-loop drops the remaining sends with the process, like any request in flight.
- **Logging, one site per fact.** `LiveDepositorMail` logs each failed recipient, never a delivered one: `warn` for `Refused` and `Malformed` (one bad stored address), `error` for `Unreachable`, each with the classified `MailError` and `auth.subject` as the account's id, never its address; and a swallowed `record` failure at `error`. `finish` logs the call's outcome once, at `info` for delivered and nobody assigned (a request-changes is a rare lifecycle event, so not `debug`), `warn` for partial, `error` for failed and unknown. `MailError` carries no address and no relay reply text by design (`identity/core/src/mail.rs`); `ProjectMail`'s derived `Debug` prints the body, so it is never logged with `{:?}`, and every instrumented function on the path is `skip_all`.
- **Where the mailer comes from.** `Identity::start` builds the mailer today and keeps it in `IdentityState`. `Identity::mailer()` hands out the same `Arc`, so a deployment has one transport. `deposit-server`'s `serve.rs` starts `Identity` before `Editor` already, so the adapter can be built between the two, from a clone of `identity_db` taken before its last move.
- **The mail's words are the editor's.** A pure function in a new `editor/web/src/mail.rs` builds `ProjectMail` from the project name, the normalized shortcode, the round's general note, the rows' Needs change decisions and notes (`context.state` over `context.changed_fields()`, the state the round snapshots), the field labels (`form::read::member_label`) and the public URL. It depends on Planning A's `Decision::NeedsChange` and `FieldReview.note`.
- **The subject is one header line.** The project name comes from the published set or, for a created project, from the depositor's draft over RDU's registration (`shell::project_label`); a line break or other control character in it would make lettre refuse or fold the header and nobody would get the mail. The subject replaces every control character with a space and collapses runs of whitespace.
- **The depositor's vocabulary.** The mail is read by a depositor, so it passes the same checks as the depositor's pages: none of *export*, *JSON*, *transfer*, *commit*, *pull request*, and no internal identifier (`editor/web/tests/depositor_vocabulary.rs`). "Please fix" matches the depositor-side label of Planning A's Phase 6.
- **The console transport logs the whole body and counts as delivered.** `ConsoleMailer` (dev and PR previews) writes subject and body to the log and never the recipient, and answers `Ok`, so the finished page says the depositors were sent an email, as a login code on the same server counts as sent. The body holds RDU's free-text notes and the project name; it reaches a log only on the console transport, which a `PROD` deployment (stage included) never runs, since `validate` refuses `EDITOR_ENV=PROD` without `EDITOR_SMTP_HOST`.
- **Settings.** `EDITOR_PUBLIC_URL` is read by `EditorConfig` (`server/src/config.rs`), trimmed of one trailing `/`, checked in `validate`, and handed to `editor-web` as `EditorSettings.public_url: Option<String>`, which `Editor::start` copies into `EditorState.public_url`. `Editor::start` logs once whether it is set.
- **Wiring churn.** `EditorState` gains `depositor_mail: Arc<dyn editor_ports::DepositorMail>` and `public_url: Option<String>`; `Editor::start` and `Editor::for_test` take the port (`for_test` leaves `public_url` unset, and a handler test sets it through the fixture's `DerefMut`); their callers are `server/src/serve.rs`, `server/src/test_support.rs` and `editor/web/src/fixtures.rs`. `editor-ports`' `visibility` already grants `identity-store`; no BUILD visibility changes.
- **Observability.** `act`'s `#[tracing::instrument]` (`editor/web/src/handlers/review.rs`) declares `mail.delivered`, `mail.failed` and `review.mail` as `tracing::field::Empty`: `Span::record` on an undeclared field records nothing. A request-changes records the counts, and `review.mail` as one of `delivered`, `partial`, `failed`, `nobody_assigned` or `unknown` (a port `Err`), the bounded outcome the finished page also renders. `review.outcome` stays the round's result, which the mail never changes. Counts and outcome only: never an address, never the body or a note.
- **Not a reversal.** The editor v1 PRD (`dasch-specs/specs/2026-05-08-rdu-metadata-editor/02-metadata-editor-v1-PRD.md`, Out of Scope) excludes "In-app notifications and a notifications table", because "a depositor sees the change when they next visit". This plan adds neither: it sends an email through the relay the login code already uses, and stores nothing new. DEV-8516 is the case of a depositor who does not visit.
- **Rationale this plan changes.** `docs/src/editor/review.md` ("Request-changes and reject both require a note") says notifications are out of scope and the note is "the only thing telling the depositor what to change"; the same premise is in a doc comment in `editor/web/src/pages/review.rs` (the reject prompt's hint), in `a_reject_with_no_note_is_refused` (`editor/web/src/handlers/review.rs`) and in a rejection test comment in `editor/web/src/handlers/sections.rs`. Request-changes now mails the depositors; reject still sends nothing, so the reject reasoning holds with the wording narrowed. `docs/src/editor/publishing-to-git.md` ("The editor sends no notification") is about approval and stays true; it is narrowed to approval. ADR-0004 is amended (below), not reversed.
- **Design context.** No Claude Design output was captured: the one UI change is a sentence in the existing finished page, using an existing Mosaic tile. **Design prerequisite:** UI design context was not finalized before planning. Implementation may need revision after Claude Design output is captured.

### ADR-0004 rewrite

`areas/deposit/docs/adr/0004-two-capabilities-identity-and-editor.md` is rewritten in place (`docs/adr/CLAUDE.md`: no amendment section, the record reads as if decided this way), with build decisions only: who receives the mail is a rule toward users and lives in `docs/src/editor/review.md`, which the ADR points to; that `mail_sends` records each delivery is implementation, in `docs/src/editor/authentication.md`.

- **Opening paragraph:** identity owns "the mail that carries them" (the login codes); it now owns the mail the editor asks it to send too.
- **What crosses the boundary:** "two ports", "`editor-web` consumes both" and "`identity-store` implements them as `LiveAuthenticator` and `LiveUserDirectory`" become three. The third, the depositor mail, takes a shortcode and a plain-text message and answers how many deliveries succeeded and failed. Identity resolves the recipients of the shortcode from its own tables (who they are: `docs/src/editor/review.md`), so no email address crosses into the editor. `identity-store` implements it as `LiveDepositorMail`.
- **The root reaches each capability through a facade:** `Identity` exposes the mailer it built at start, which `deposit-server` hands to `LiveDepositorMail` without naming its type.
- **The shape, `identity-store`:** the `Live*` adapters implementing `editor-ports` include the depositor mail.
- **Considered Options**, each written in the form the record's existing entries use (the option in bold, then "rejected:" and the reason):
  - A port answering a project's addresses beside one sending to an address. Rejected: addresses would enter `editor-web`, and the editor would choose recipients over identity's data.
  - Identity writing the mail from the review's fields and notes. Rejected: identity would hold the review's vocabulary.
  - The root constructing the mailer and handing it to both `Identity` and `LiveDepositorMail`. Rejected: the SMTP settings would leave `IdentitySettings` and `Identity::start` would change shape, for one transport either way.
- **`Enforced by:`** gains "`editor-ports` carries no email address (**review**)".

The capability split, the two databases and every other enforcement entry stand. `editor-ports` stays `std` only, and `identity-store` stays the only identity crate an `editor-*` crate's port is implemented in. `ARCH-MAP.md` gains the same Editor boundary rule: `editor-ports` carries no email address, and a mail's recipients are resolved in `identity-store` (**review**: a string field's contents cannot be checked by structure).

### Accessibility

Design system: Mosaic (`modules/mosaic/tiles`). One view changes: the finished page after "Request changes" (`page::finished`, RDU only).

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|-----------------|-------------------------|---------------|---------------------|--------------|---------------|
| Finished page body after "Request changes" | Plain paragraph, as today | Unchanged | "The project is a draft again and the depositor can edit it. Your notes are on their form, and the fields you accepted are fixed until they submit again." | Static text | None |
| Notification outcome on the finished page | Delivered: a plain paragraph after the body text. Nobody assigned, partial, failed or unknown: Mosaic `alert`, tone `Warning`, content only (no alert title, no heading added) | Not focusable; read in order after the body, before "Back to the review queue", which stays the page's first Tab stop | Delivered: "The depositors assigned to this project were sent an email." Nobody assigned: "No depositor is assigned to this project, so nobody was sent an email. Assign one on the depositors page, or tell the depositor yourself." Partial or failed: "The email to the depositors could not be sent to everyone (N of M reached). Tell them yourself that changes are needed." Unknown: "It is not known whether the email to the depositors was sent. Tell them yourself that changes are needed." | Static text, never a control: nothing to disable or hide from the keyboard; the delivered case renders no alert | None. `Warning` renders with no role (only `Danger` carries `role="alert"`), which is right for text present when the page loads: the page replaces the document and its heading is read first. `Danger` is the tile's tone for a submission that did not go through, and the round did |

- **Contrast:** the `Warning` alert is the one new coloured surface; the axe test below measures it on the rendered page.
- **Reflow:** the alert's text wraps at 320px and 400% zoom; it holds no fixed-width content.
- **Landmark:** the page renders inside the shell's `<main id="main">` (`shell/src/view.rs`), which the E2E assertion scopes to.

## Implementation Phases

Reviewers for the phase review, from `eng.yaml` plus this change: `eng:review:reference-reviewer`, `eng:review:security-reviewer`, `eng:review:accessibility-reviewer`, `eng:review:ivan-reviewer`, `eng:review:rust-reviewer`, `eng:review:observability-reviewer`, and `dune:dune-reviewer` (the change crosses the identity/editor capability boundary).

#### Phase 1: The depositors are mailed when RDU requests changes

DEV-8516. Files: `editor/ports/src/lib.rs`, `editor/ports/src/fake.rs`, `identity/store/src/live.rs`, `identity/store/src/lib.rs`, `identity/store/src/mail.rs`, `identity/store/src/test_support.rs`, `identity/web/src/lib.rs`, `identity/web/src/fixtures.rs`, `editor/web/src/mail.rs`, `editor/web/src/lib.rs`, `editor/web/src/shell.rs`, `editor/web/src/handlers/review.rs`, `editor/web/src/handlers/sections.rs`, `editor/web/src/pages/review.rs`, `editor/web/src/fixtures.rs`, `editor/web/tests/depositor_vocabulary.rs`, `editor/web-e2e-tests/tests/review-outcomes.spec.ts`, `editor/web-e2e-tests/tests/accessibility.spec.ts`, `server/src/config.rs`, `server/src/editor.rs`, `server/src/serve.rs`, `server/src/test_support.rs`, `server/src/cross_capability.rs`, the docs below.

- [ ] `editor-ports`: `ProjectMail`, `MailReport` and the `DepositorMail` trait as in Technical Considerations, with doc comments saying no address crosses
- [ ] `editor-ports` module doc names the third port and its fake
- [ ] `editor-ports` fake: `FakeDepositorMail` recording every `ProjectMail` and answering a configured `MailReport`, with `failing()` answering `Unavailable`
- [ ] `identity-store`: `LiveDepositorMail::new(store, mailer)` in `live.rs`, exported beside `LiveAuthenticator` and `LiveUserDirectory`, with the module docs of `live.rs` and `lib.rs` naming it
- [ ] `LiveDepositorMail` selects the recipients of decision 2 through one private predicate naming `Actor::may_reach` as its twin, sends one `Mail` per recipient in a spawned, `'static` task run `.in_current_span()` and awaited, records each delivery with `MailSendRepository::record`, stops at `Unreachable` counting the rest as failed, and continues after `Refused` and `Malformed`
- [ ] `LiveDepositorMail` maps a `JoinError` to `Unavailable`, logged at `error`, and logs each failed recipient at the level in "Logging, one site per fact" with `auth.subject`, never an address
- [ ] `identity/store/src/test_support.rs`: a `ScriptedMailer` recording each recipient and answering a per-call list of results (`Ok`, or a given `MailError`), with an optional gate that signals after its first send and holds the next until released; and a `Faults.user_list` that fails `UserRepository::list`
- [ ] Store test: two assigned depositors, one depositor on another project, one RDU account, one Staff-only account holding the shortcode; a `ScriptedMailer` receives exactly the two depositors' mails, and `mail_sends` holds two rows
- [ ] Store test: an account in `rdu` and `depositor` assigned the shortcode is mailed
- [ ] Store test: a shortcode held as `0ABC` matches a project keyed `0abc`
- [ ] Store test: nobody assigned answers `MailReport { delivered: 0, failed: 0 }` and sends nothing
- [ ] Store test: an `Unreachable` first send answers `failed` equal to the recipient count and sends no second message; a `Refused` first send and a `Malformed` first send each still send to the second recipient
- [ ] Store test: with two recipients and a gated `ScriptedMailer`, the `mail_depositors` future is dropped once the first send is signalled, the gate released, and both recipients still receive their mail and `mail_sends` holds two rows (fails without the spawn)
- [ ] Store test: a failing `MailSendRepository::record` (`FaultyStore`) still answers the delivery as delivered
- [ ] Store test: a failing `UserRepository::list` (`FaultyStore`, `Faults.user_list`) answers `Unavailable`
- [ ] `ConsoleMailer::describe` says mail, not only login codes, is written to the log
- [ ] `identity-web`: `Identity::mailer()` returns the `Arc<dyn Mailer>` the facade built
- [ ] `editor-web`: `EditorSettings.public_url: Option<String>`; `EditorState.public_url` and `EditorState.depositor_mail`; `Editor::start` and `Editor::for_test` take the port, and `Editor::start` logs whether a public URL is set
- [ ] `editor/web/src/fixtures.rs`: `TestState` holds the `Arc<FakeDepositorMail>` it passes to `Editor::for_test`, so handler tests can read it back; `public_url` is set on a `mut` state before `test_app`
- [ ] `editor/web/src/mail.rs` (a `pub` module, so `editor/web/tests/depositor_vocabulary.rs` can reach it; only `changes_requested` is `pub`, its helpers private): `pub fn changes_requested(..) -> ProjectMail` building the subject and body as in Proposed Solution, from the project name, the normalized shortcode, the general note, the changed rows' Needs change decisions with their notes in row order, `member_label`, and the public URL
- [ ] The subject replaces control characters with a space and collapses whitespace runs
- [ ] Unit test: two Needs change fields, one with a note, and a general note; the body lists both labels in row order, the note after its label, the general note, and `<public url>/projects/<shortcode>`
- [ ] Unit test: no general note leaves out "RDU's note"; no Needs change field leaves out the field list
- [ ] Unit test: no public URL gives the sign-in sentence and no `http`
- [ ] Unit test: a project name holding a line break gives a one-line subject
- [ ] `act`'s `#[tracing::instrument]` declares `mail.delivered`, `mail.failed` and `review.mail` as `tracing::field::Empty`
- [ ] `finish` in `editor/web/src/handlers/review.rs`: in the `Transition::Applied` arm of a request-changes, call `mail_depositors` with `mail::changes_requested(..)` before `refresh_menu`, record the counts and `review.mail` on the span, and log the outcome once at the level in "Logging, one site per fact"
- [ ] `page::finished` takes the notification outcome for `ChangesRequested` and renders it as in the Accessibility table, with the body text given there
- [ ] Handler test: request-changes with one Needs change field and a note, reviewed at `/review/0801D` for a project keyed `0801d`, sends one `ProjectMail` for `0801d` whose body holds the field's label and note and a link with `0801d`, and the finished page says the depositors were sent an email
- [ ] Handler test: approve and reject send no mail
- [ ] Handler test: a request-changes refused (a note missing, an undecided field) sends no mail
- [ ] Handler test: a request-changes answered `AlreadyReviewed` sends no mail (seed a submission already finished with its row still present, as `an_approved_record_is_not_a_queue_entry` does)
- [ ] Handler test: a failing port still writes the round and returns the draft, and the finished page carries the unknown-outcome warning
- [ ] Handler test: a report of one delivered and one failed renders "1 of 2 reached"
- [ ] Handler test: a report of zero recipients renders the nobody-assigned warning
- [ ] Handler test: the request's span carries `mail.delivered`, `mail.failed` and `review.mail` after a request-changes
- [ ] `editor/web/tests/depositor_vocabulary.rs`: the mail's subject and body, with a field list, a note and a link, contain no forbidden word and no internal identifier
- [ ] E2E (`review-outcomes.spec.ts`, "Request changes with a note…"): the finished page's `main` holds the delivered sentence (the E2E depositor is assigned `CHANGES_REQUESTED_SHORTCODE`, and the console transport counts as delivered), before the "Back to the review queue" link in document order
- [ ] `accessibility.spec.ts`: the finished page after a request-changes has no violations
- [ ] `server/src/config.rs`: `EDITOR_PUBLIC_URL` into `EditorConfig.public_url`, one trailing `/` trimmed; `validate` refuses a value not starting with `http://` or `https://`
- [ ] Config tests: a value with a trailing slash is trimmed; `deposit.dasch.swiss` without a scheme is refused; unset is `None`
- [ ] `server/src/editor.rs` passes `public_url` into `EditorSettings`
- [ ] `server/src/serve.rs` builds `identity_store::LiveDepositorMail::new(identity_db.clone(), identity.mailer())` and passes it to `Editor::start`
- [ ] `server/src/test_support.rs` builds `LiveDepositorMail` over its `RecordingMailer`
- [ ] Cross-capability test (`server/src/cross_capability.rs`): RDU requests changes on a project with one assigned depositor and one unassigned (a Datastar post: the `datastar-request` header the review form sends); the `RecordingMailer` holds one mail, to the assigned depositor, and `mail_sends` holds its row
- [ ] `identity-web` exports `capture_logs` (`fixtures.rs`) behind `test-support`; a cross-capability test under it, on a current-thread runtime (the capture's sink is thread-local, and the spawned loop must log on the test's thread), with a delivering and with a failing `RecordingMailer`, finds neither recipient address nor the mail's body or note text in any event or span
- [ ] Rewrite ADR-0004 in place as in "ADR-0004 rewrite"
- [ ] Update `docs/src/editor/review.md`: a subsection on the mail request-changes sends (recipients, contents, after commit, what the reviewer sees on failure); the note rule's paragraph no longer says notifications are out of scope, and says reject sends no mail
- [ ] Narrow the "notifications are out of scope" wording to "reject sends no mail" in the reject hint's doc comment (`editor/web/src/pages/review.rs`), in `a_reject_with_no_note_is_refused` (`editor/web/src/handlers/review.rs`) and in the rejection test comment in `editor/web/src/handlers/sections.rs`
- [ ] The request-changes prompt's hint (`confirm_note`, `editor/web/src/pages/review.rs`) says the depositor reads the note on their form and in an email
- [ ] Update `docs/src/editor/publishing-to-git.md` step 4: the editor sends no notification on approval
- [ ] Update `docs/src/editor/authentication.md`: `mail_sends` also records the request-changes mail, which both caps count but which no cap refuses, and why
- [ ] Update `docs/src/editor/operations.md`: `EDITOR_PUBLIC_URL` in the configuration table, set apart from the pull-request run's `EDITOR_BASE_URL`; the "Login and mail" section names the request-changes mail, and says the console transport logs its body and counts it as delivered
- [ ] Update `docs/src/editor/observability.md`: a short section on the review span and the request-changes mail (`review.outcome`, `review.mail` and its values, the two counts, the log levels, `auth.subject` on a failed recipient), and the no-address rule naming `LiveDepositorMail` beside the login path; the console transport logs a request-changes mail's body
- [ ] Update `identity/CONTEXT.md`: a **Mail send** term (a message the transport accepted, a login code or a request-changes mail; what the caps count)
- [ ] Update `editor/CONTEXT.md` relationships: a request for changes mails the project's Depositors
- [ ] Run `/dune:dune-map update` for the Editor, Identity and Deposit server components: `editor-ports` lists `DepositorMail` and `FakeDepositorMail`; `identity-store` lists `LiveDepositorMail`; `identity-web`'s public interface adds `Identity::mailer`; Identity's Durable state names `LiveDepositorMail` among the callers that write `identity.sqlite` (`mail_sends`); Deposit server's entry names `LiveDepositorMail` and `EDITOR_PUBLIC_URL`
- [ ] `ARCH-MAP.md` Editor boundary rules: `editor-ports` carries no email address, and a mail's recipients are resolved in `identity-store` (**review**)
- [ ] Run `just check && just test`; both pass
- [ ] Run `just test-e2e-editor` and `just test-a11y-editor`; both pass
- [ ] Run `eng:test-browser` on the finished page after a request-changes; no defect reported
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Set `EDITOR_PUBLIC_URL` for the deposit service in ops-deploy: stage `https://deposit.stage.dasch.swiss`, prod `https://deposit.dasch.swiss` | Owner | after ship | ops-deploy is another repository, and a deploy change is the owner's decision |
| H2 | On stage, request changes on project 1111 and confirm the assigned depositor receives the mail with a working link | Owner or Daniela | after ship | Needs a real mailbox on the stage relay |
| H3 | Close DEV-8516 with a pointer to the PR | Owner | after ship | A reply to the reporter goes out under the owner's name |

## Acceptance Criteria

- [ ] After "Request changes", every account that reaches the project as a depositor receives one plain-text mail naming the project, listing each Needs change field with its note, carrying the general note when there is one, and linking `<EDITOR_PUBLIC_URL>/projects/<shortcode>` when the setting is set (DEV-8516)
- [ ] RDU-only and Staff-only accounts and depositors of other projects receive nothing
- [ ] Approve and reject send no mail
- [ ] A failed, partial or unknown send never undoes the round; the finished page tells the reviewer how many depositors were reached, or that it is not known, and to tell them themselves
- [ ] With nobody assigned, the finished page says nobody was sent an email
- [ ] No `editor-*` crate receives an email address: the port's types carry none
- [ ] No recipient address, mail body or note reaches a log line or span on any send path
- [ ] Every delivery is recorded in `mail_sends`; a failed record is logged and does not turn the delivery into a failure
- [ ] The finished page's notification text comes before "Back to the review queue" in reading order, and `just test-a11y-editor` passes on the finished page
- [ ] `just check && just test`, `just test-e2e-editor` and `just test-a11y-editor` pass

## Dependencies & Risks

- **Planning A's Phase 3 first.** The mail reads `Decision::NeedsChange` and `FieldReview.note`, which `01-feat-review-round-model-plan.md` Phase 3 adds. This plan executes after that plan has merged, or stacked on its PR while it is open (`docs/src/git-conventions.md`). Before Phase 3 lands, the only feedback a round carries is the general note.
- **A slow relay holds the reviewer's request.** lettre's 60 s timeout applies per SMTP command, as for a login code. A down relay stops the loop at its first `Unreachable`; a slow but answering relay is waited on for every recipient. A project has one or two depositors, so the wait stays the login code's wait times two.
- **No link until H1.** Until ops-deploy sets `EDITOR_PUBLIC_URL`, stage and prod mails carry the sign-in sentence instead of a link. Not a failure; `Editor::start` logs it.
- **Shared relay budget.** Notifications count toward the global cap of 500 a day. A request-changes is rare next to login codes; if the cap ever binds, login codes are refused first, which the existing log line names.

## Success Metrics

- Rerunning the stage 1111 scenario ("Request changes" with a note) delivers one mail to the project's assigned depositor, where today the only mail from `noreply@dasch.swiss` is the sign-in code.
- The mail alone names every field marked Needs change and its note.

## References

- Linear: DEV-8516; project P-DEV-434
- Roadmap (local, not committed): `.claude/tmp/rdu-review-one-pass-roadmap.md`, "Planning B: notification mail"
- Planning A: `docs/specs/2026-12-14-rdu-review-one-pass/01-feat-review-round-model-plan.md` (Phase 3: `Decision::NeedsChange`, `FieldReview.note`; Phase 6: the depositor's "Please fix" wording)
- ADR: `areas/deposit/docs/adr/0004-two-capabilities-identity-and-editor.md`; ADR-0003 (ports point from the consumer)
- `ARCH-MAP.md`: Editor and Identity components, boundary rules
- `identity/core/src/records.rs`: `Group`, `Groups::has`, `User`; `identity/core/src/mail.rs`: `Mail`, `MailError`, `Mailer`; `identity/store/src/mail.rs`: `mailer`, `SmtpMailer`, `ConsoleMailer`; `identity/store/src/live.rs`: `LiveAuthenticator`, `LiveUserDirectory`; `identity/store/src/mail_sends.rs`; `identity/web/src/handlers/login.rs`: the code mail, `record_send`; `identity/web/src/test_support.rs`: `RecordingMailer`
- `editor/ports/src/lib.rs`: `PortFuture`, `Unavailable`, `Actor::may_reach`; `editor/web/src/handlers/review.rs`: `finish`, `finished`; `editor/web/src/pages/review.rs`: `finished`, `Finished`, `confirm_note`; `editor/web/src/form/read.rs`: `member_label`; `editor/web/src/shell.rs`: `project_label`
- `shell/src/sign_in.rs`: `login_url`, `safe_next`
- `server/src/serve.rs`, `server/src/config.rs` (`EditorConfig`, `validate`), `server/src/editor.rs`; `editor/pull-requests/src/config.rs` (`EDITOR_BASE_URL`, the pull-request run's own setting)
- `docs/src/editor/review.md`, `docs/src/editor/authentication.md`, `docs/src/editor/operations.md`, `docs/src/editor/publishing-to-git.md`
- Learnings: `docs/learnings/test-setup/env-gated-live-tests-pass-vacuously.md` (no live SMTP test; the recording mailer stays the default)
