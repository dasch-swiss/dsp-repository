# Online is derived at startup from the baked-in published set, never stored

Of the five depositor-facing project states, only three are stored. Online is derived by comparing each local record with the published set baked into the editor image (`EDITOR_DATA_DIR`), once, at startup, in `editor-web`'s `reconcile` module (`areas/deposit/editor/web/src/reconcile.rs`), through `editor_core::review::diff`, the same comparison the review surface renders from, skipping the display-only members git owns for a published project (`editor_core::form::registry::GIT_OWNED`). The pass writes three things and nothing else: it deletes an approved record whose data the published set now carries (REQ-2.4), it stamps `entity_proposals.retired_at` on an accepted new-entity proposal whose entity has appeared in the published set, and it ends the registration of a created project the published set carries, deleting its `created_projects` row and keeping its draft, which becomes an ordinary draft of the published project. Online is a resting state, not a transition (`docs/src/editor/status.md`).

Online is derived because nothing in the editor learns that a change has shipped except by looking at the data the deployment carries. Once is enough: the published set is baked into the image and cannot change while the process runs, so the moment a deployment carrying an approved change starts is the moment that change is Online (`docs/src/editor/status.md`, opening section). And it must be a resting state: REQ-2.4 discards the local record and a review round does not keep the approved payload, so after the discard nothing anywhere records that a change shipped; were Online only the moment of the transition, no depositor would ever see it (`status.md`, "Online is a resting state").

Stated so a violation is describable: no column stores Online; nothing polls the repository or receives a webhook; the comparison is `editor_core::review::diff` and no second implementation, whichever members it skips; the startup pass deletes approved records, retires proposals and ends the registration of a created project the published set carries, and writes nothing else; a failure of the pass is not fatal (`status.md`, "What the pass writes").

## Considered Options

- **Derive at startup from the baked-in set (chosen).**
- **Store Online at the moment of a transition** — rejected: after REQ-2.4's discard nothing records that a change shipped, so a stored transition would never be seen (`status.md`, "Online is a resting state").
- **Poll the repository or take a webhook at runtime** — rejected: the published set is baked into the image and cannot change while the process runs, so polling finds nothing new.

## Consequences

- A change is Online at the next deployment, never before; `/editor/states` shows the expected wait.
- A record whose pull request merged with reviewer edits reads Waiting for release indefinitely, and RDU resolves it by discarding it from `/editor/approved` (`docs/src/editor/publishing-to-git.md`, "What RDU sees in the editor").
- The published set stays the editor's, loaded once at start by the `Editor` facade and held, not behind a port (`docs/src/editor/project-representation.md`, "The published set"; `areas/deposit/ADR-0004`, the `Editor` facade). `editor-store`'s `LiveOpenWork` loads the same files a second time for identity's `OpenWork::unknown_projects`: `deposit-server`, which may not depend on `editor-core` (`areas/deposit/ADR-0004`), cannot hand it the `PublishedProjects` the facade holds, and both are snapshots of one directory, so the two agree until the next restart.

Enforced by: the `reconcile` tests in `editor-web` pin the discard, the dropped-upstream case, the retirement and the end of a created project's registration (**static-analysis**); the single-comparison rule by **review**.
